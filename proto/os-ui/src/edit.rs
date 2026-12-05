//! Pure text-editing state for the shared input (input.rs).
//!
//! The buffer keeps its caret, selection, undo history and mention query without depending on
//! GPUI, so every editing rule can be unit tested. Offsets are UTF-8 byte offsets and always sit
//! on grapheme cluster boundaries: the caret never lands inside an emoji sequence, a flag or a
//! letter written with a combining mark.
//!
//! Words are runs of letters, digits and `_` (any script: `çğıİöşü` are letters). An apostrophe
//! ends a word, so `Ankara'da` is two words and Ctrl+Backspace removes `da` first.
//!
//! Undo groups: typed characters coalesce until a new word starts (typing after a space), runs of
//! single-character Backspace / Delete coalesce, an IME composition is one step from its first
//! preedit to its commit, and everything else (a paste, a cut, a word deletion, a line break) is a
//! step of its own. Undo and redo bring the selection back with the text.

use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Clone)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

/// The kind of the edit the next one may merge into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Typing,
    Deleting,
    Composing,
}

/// Undo steps kept; older ones are dropped.
const HISTORY: usize = 500;

/// A text buffer with a caret, a selection anchor and a grouping undo history.
#[derive(Clone)]
pub struct EditBuffer {
    text: String,
    caret: usize,
    anchor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    group: Option<Group>,
    max_chars: Option<usize>,
}

impl Default for EditBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Where cut and copy put text and paste takes it from: the system clipboard in the app, a plain
/// string in tests.
pub trait Clipboard {
    fn read_text(&mut self) -> Option<String>;
    fn write_text(&mut self, text: String);
}

/// A caret movement; `Command::Move` collapses the selection, `Command::Select` extends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    /// One logical line up or down (the input moves by wrapped rows itself when it has a layout).
    Up,
    Down,
}

/// Everything a key can do to a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Move(Motion),
    Select(Motion),
    SelectAll,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
    Newline,
    Tab,
    Type(String),
}

/// What a field allows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// One line: line breaks are neither typed nor kept from a paste (they become spaces).
    pub single_line: bool,
    /// A password: its text never leaves (no cut, no copy).
    pub masked: bool,
    /// Selectable and copyable, never edited.
    pub read_only: bool,
    /// Tab types a tab character (else it is left to the host, which moves the focus).
    pub tab_inserts: bool,
}

impl Policy {
    /// Text coming in (paste, typing, IME): line ends normalized; a one-line field gets spaces for them.
    pub fn incoming(&self, text: &str) -> String {
        let text = normalize_newlines(text);
        if self.single_line && text.contains('\n') {
            text.trim_end_matches('\n').replace('\n', " ")
        } else {
            text
        }
    }
}

/// `\r\n` and lone `\r` as `\n`.
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl EditBuffer {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            caret: 0,
            anchor: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            group: None,
            max_chars: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The normalized selection range, empty when the caret and anchor meet.
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn selection_reversed(&self) -> bool {
        self.caret < self.anchor
    }

    /// The most characters the text may hold (None: no limit). Typed, pasted and composed text is cut
    /// to fit; text the host sets is kept whole.
    pub fn set_max_chars(&mut self, max: Option<usize>) {
        self.max_chars = max;
    }

    pub fn max_chars(&self) -> Option<usize> {
        self.max_chars
    }

    /// Replace the whole document and put the caret at its end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.group = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.group = None;
    }

    pub fn select_range(&mut self, range: Range<usize>) {
        self.anchor = self.boundary(range.start.min(self.text.len()));
        self.caret = self.boundary(range.end.min(self.text.len()));
        self.group = None;
    }

    /// Move the caret, or extend the selection when `extend` is true.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.boundary(offset.min(self.text.len()));
        self.caret = offset;
        if !extend {
            self.anchor = offset;
        }
        self.group = None;
    }

    /// Ends the current undo group: the next edit is a step of its own.
    pub fn break_group(&mut self) {
        self.group = None;
    }

    /// Replace `range` with `new_text` as one undoable edit.
    pub fn replace_range(&mut self, range: Range<usize>, new_text: &str) {
        self.replace_grouped(range, new_text, None);
    }

    /// An IME preedit or commit replacing `range`: every step of one composition is one undo step.
    /// Returns where the composed text landed.
    pub fn compose(&mut self, range: Range<usize>, new_text: &str) -> Range<usize> {
        self.replace_grouped(range, new_text, Some(Group::Composing))
    }

    fn replace_grouped(&mut self, range: Range<usize>, new_text: &str, group: Option<Group>) -> Range<usize> {
        let start = self.boundary(range.start.min(self.text.len()));
        let end = self.boundary(range.end.min(self.text.len()));
        let (start, end) = (start.min(end), start.max(end));
        let new_text = self.fit(start..end, new_text);
        if start == end && new_text.is_empty() {
            return start..start;
        }
        self.begin_edit(group);
        self.text.replace_range(start..end, new_text);
        self.caret = start + new_text.len();
        self.anchor = self.caret;
        self.group = group;
        start..self.caret
    }

    pub fn insert(&mut self, new_text: &str) {
        let selection = self.selection();
        let new_text = self.fit(selection.clone(), new_text);
        if new_text.is_empty() {
            return;
        }
        let single = selection.is_empty() && !new_text.contains('\n') && new_text.graphemes(true).count() == 1;
        // A word typed after a space starts its own undo step.
        let starts_word = single
            && !new_text.chars().all(char::is_whitespace)
            && self.text[..selection.start].chars().next_back().is_some_and(char::is_whitespace);
        if starts_word || self.group != Some(Group::Typing) {
            self.group = None;
        }
        let group = single.then_some(Group::Typing);
        self.begin_edit(group);
        self.text.replace_range(selection.clone(), new_text);
        self.caret = selection.start + new_text.len();
        self.anchor = self.caret;
        self.group = group;
    }

    pub fn newline(&mut self) {
        self.group = None;
        self.insert("\n");
        self.group = None;
    }

    pub fn backspace(&mut self) {
        let selection = self.selection();
        if selection.is_empty() {
            let start = self.previous_boundary(self.caret);
            if start == self.caret {
                return;
            }
            self.remove(start..self.caret, Some(Group::Deleting));
        } else {
            self.remove(selection, None);
        }
    }

    pub fn delete(&mut self) {
        let selection = self.selection();
        if selection.is_empty() {
            let end = self.next_boundary(self.caret);
            if end == self.caret {
                return;
            }
            self.remove(self.caret..end, Some(Group::Deleting));
        } else {
            self.remove(selection, None);
        }
    }

    pub fn delete_word_left(&mut self) {
        let selection = self.selection();
        if !selection.is_empty() {
            self.remove(selection, None);
            return;
        }
        let start = self.word_start(self.caret);
        if start != self.caret {
            self.remove(start..self.caret, None);
        }
    }

    pub fn delete_word_right(&mut self) {
        let selection = self.selection();
        if !selection.is_empty() {
            self.remove(selection, None);
            return;
        }
        let end = self.word_end(self.caret);
        if end != self.caret {
            self.remove(self.caret..end, None);
        }
    }

    fn remove(&mut self, range: Range<usize>, group: Option<Group>) {
        self.begin_edit(group);
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = range.start;
        self.group = group;
    }

    pub fn move_left(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_empty() {
            self.previous_boundary(self.caret)
        } else {
            selection.start
        };
        self.move_to(target, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_empty() {
            self.next_boundary(self.caret)
        } else {
            selection.end
        };
        self.move_to(target, extend);
    }

    pub fn word_left(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_empty() {
            self.word_start(self.caret)
        } else {
            selection.start
        };
        self.move_to(target, extend);
    }

    pub fn word_right(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_empty() {
            self.word_end(self.caret)
        } else {
            selection.end
        };
        self.move_to(target, extend);
    }

    pub fn move_up(&mut self, extend: bool) {
        let target = self.vertical_target(false);
        self.move_to(target, extend);
    }

    pub fn move_down(&mut self, extend: bool) {
        let target = self.vertical_target(true);
        self.move_to(target, extend);
    }

    /// The document start (Ctrl+Home).
    pub fn move_home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    /// The document end (Ctrl+End).
    pub fn move_end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    pub fn move_line_start(&mut self, extend: bool) {
        let target = self.line_start(self.caret);
        self.move_to(target, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        let target = self.line_end(self.caret);
        self.move_to(target, extend);
    }

    /// Moves as `motion` says, extending the selection when `extend`.
    pub fn motion(&mut self, motion: Motion, extend: bool) {
        match motion {
            Motion::Left => self.move_left(extend),
            Motion::Right => self.move_right(extend),
            Motion::WordLeft => self.word_left(extend),
            Motion::WordRight => self.word_right(extend),
            Motion::LineStart => self.move_line_start(extend),
            Motion::LineEnd => self.move_line_end(extend),
            Motion::DocStart => self.move_home(extend),
            Motion::DocEnd => self.move_end(extend),
            Motion::Up => self.move_up(extend),
            Motion::Down => self.move_down(extend),
        }
    }

    /// Select the word under `offset`. Punctuation selects the single character it touches.
    pub fn select_word_at(&mut self, offset: usize) {
        let position = self.boundary(offset.min(self.text.len()));
        let target = if position < self.text.len() {
            position..self.next_boundary(position)
        } else if position > 0 {
            self.previous_boundary(position)..position
        } else {
            0..0
        };

        if target.is_empty() || !is_word_grapheme(&self.text[target.clone()]) {
            self.anchor = target.start;
            self.caret = target.end;
            self.group = None;
            return;
        }

        let mut start = target.start;
        while start > 0 {
            let previous = self.previous_boundary(start);
            if is_word_grapheme(&self.text[previous..start]) {
                start = previous;
            } else {
                break;
            }
        }
        let mut end = target.end;
        while end < self.text.len() {
            let next = self.next_boundary(end);
            if is_word_grapheme(&self.text[end..next]) {
                end = next;
            } else {
                break;
            }
        }
        self.anchor = start;
        self.caret = end;
        self.group = None;
    }

    /// Select the line (between line breaks, the break left out) under `offset`: a triple click.
    pub fn select_line_at(&mut self, offset: usize) {
        let offset = self.boundary(offset.min(self.text.len()));
        self.anchor = self.line_start(offset);
        self.caret = self.line_end(offset);
        self.group = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Copies the selection; nothing when it is empty or the field is masked. Returns true if copied.
    pub fn copy_to(&self, clipboard: &mut dyn Clipboard, policy: &Policy) -> bool {
        let text = self.selected_text();
        if policy.masked || text.is_empty() {
            return false;
        }
        clipboard.write_text(text.to_string());
        true
    }

    /// Runs `command` under `policy`; returns true when the text changed.
    pub fn apply(&mut self, command: &Command, policy: &Policy, clipboard: &mut dyn Clipboard) -> bool {
        let before = self.text.clone();
        match command {
            Command::Move(motion) => self.motion(*motion, false),
            Command::Select(motion) => self.motion(*motion, true),
            Command::SelectAll => self.select_all(),
            Command::Copy => {
                self.copy_to(clipboard, policy);
            }
            _ if policy.read_only => {}
            Command::Backspace => self.backspace(),
            Command::Delete => self.delete(),
            Command::DeleteWordLeft => self.delete_word_left(),
            Command::DeleteWordRight => self.delete_word_right(),
            Command::Cut => {
                if self.copy_to(clipboard, policy) {
                    let selection = self.selection();
                    self.replace_range(selection, "");
                }
            }
            Command::Paste => {
                if let Some(text) = clipboard.read_text() {
                    let text = policy.incoming(&text);
                    self.group = None;
                    self.insert(&text);
                    self.group = None;
                }
            }
            Command::Undo => {
                self.undo();
            }
            Command::Redo => {
                self.redo();
            }
            Command::Newline => {
                if !policy.single_line {
                    self.newline();
                }
            }
            Command::Tab => {
                if policy.tab_inserts {
                    self.insert("\t");
                }
            }
            Command::Type(text) => {
                let text = policy.incoming(text);
                self.insert(&text);
            }
        }
        before != self.text
    }

    /// The active mention immediately before the caret: its trigger (`@` or `$`) and the query
    /// after it.
    pub fn mention_query(&self) -> Option<(char, String)> {
        self.mention_span().map(|span| {
            let trigger = self.text[span.clone()].chars().next().unwrap_or('@');
            (trigger, self.text[span.start + trigger.len_utf8()..span.end].to_string())
        })
    }

    /// Replace the active mention, trigger included, with `replacement`.
    pub fn replace_mention(&mut self, replacement: &str) -> bool {
        let Some(span) = self.mention_span() else {
            return false;
        };
        self.replace_range(span, replacement);
        true
    }

    /// The part of `new_text` that fits when it replaces `removed` (whole grapheme clusters only).
    fn fit<'a>(&self, removed: Range<usize>, new_text: &'a str) -> &'a str {
        let Some(max) = self.max_chars else { return new_text };
        let kept = self.text.chars().count() - self.text[removed].chars().count();
        let room = max.saturating_sub(kept);
        let mut used = 0;
        let mut end = 0;
        for (index, grapheme) in new_text.grapheme_indices(true) {
            let count = grapheme.chars().count();
            if used + count > room {
                break;
            }
            used += count;
            end = index + grapheme.len();
        }
        &new_text[..end]
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), caret: self.caret, anchor: self.anchor }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.caret = self.boundary(snapshot.caret.min(self.text.len()));
        self.anchor = self.boundary(snapshot.anchor.min(self.text.len()));
        self.group = None;
    }

    /// Records the state before an edit unless it merges into the open group of the same kind.
    fn begin_edit(&mut self, group: Option<Group>) {
        if group.is_none() || group != self.group {
            self.undo.push(self.snapshot());
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn mention_span(&self) -> Option<Range<usize>> {
        let mut position = self.caret;
        while let Some((index, ch)) = self.text[..position].char_indices().next_back() {
            if MENTION_TRIGGERS.contains(&ch) {
                let starts_word = self.text[..index]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
                return starts_word.then_some(index..self.caret);
            }
            if !is_mention_char(ch) {
                return None;
            }
            position = index;
        }
        None
    }

    fn vertical_target(&self, down: bool) -> usize {
        let line_start = self.line_start(self.caret);
        let line_end = self.line_end(self.caret);
        let column = self.text[line_start..self.caret].graphemes(true).count();
        if down {
            if line_end >= self.text.len() {
                return self.text.len();
            }
            let next_start = line_end + 1;
            let next_end = self.line_end(next_start);
            grapheme_offset(&self.text, next_start, next_end, column)
        } else if line_start == 0 {
            0
        } else {
            let previous_end = line_start - 1;
            let previous_start = self.line_start(previous_end);
            grapheme_offset(&self.text, previous_start, previous_end, column)
        }
    }

    fn line_start(&self, offset: usize) -> usize {
        self.text[..offset].rfind('\n').map_or(0, |index| index + 1)
    }

    fn line_end(&self, offset: usize) -> usize {
        self.text[offset..].find('\n').map_or(self.text.len(), |index| offset + index)
    }

    fn word_start(&self, offset: usize) -> usize {
        let mut position = offset;
        while position > 0 {
            let previous = self.previous_boundary(position);
            if is_word_grapheme(&self.text[previous..position]) {
                break;
            }
            position = previous;
        }
        while position > 0 {
            let previous = self.previous_boundary(position);
            if is_word_grapheme(&self.text[previous..position]) {
                position = previous;
            } else {
                break;
            }
        }
        position
    }

    fn word_end(&self, offset: usize) -> usize {
        let mut position = offset;
        while position < self.text.len() {
            let next = self.next_boundary(position);
            if is_word_grapheme(&self.text[position..next]) {
                break;
            }
            position = next;
        }
        while position < self.text.len() {
            let next = self.next_boundary(position);
            if is_word_grapheme(&self.text[position..next]) {
                position = next;
            } else {
                break;
            }
        }
        position
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor.prev_boundary(&self.text, 0).ok().flatten().unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor.next_boundary(&self.text, 0).ok().flatten().unwrap_or(self.text.len())
    }

    /// `offset` snapped back to a grapheme cluster boundary.
    fn boundary(&self, offset: usize) -> usize {
        if offset >= self.text.len() {
            return self.text.len();
        }
        let mut offset = offset;
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        match cursor.is_boundary(&self.text, 0) {
            Ok(false) => self.previous_boundary(offset),
            Ok(true) | Err(_) => offset,
        }
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// A grapheme cluster that belongs to a word: its base character is a letter, digit or `_`.
fn is_word_grapheme(grapheme: &str) -> bool {
    grapheme.chars().next().is_some_and(is_word_char)
}

/// Characters that start a mention at the beginning of a word.
pub const MENTION_TRIGGERS: [char; 2] = ['@', '$'];

/// Word characters plus the ones a path needs (`~/Documents/notes.md`).
fn is_mention_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '~')
}

/// The offset `count` grapheme clusters into `text[start..end]` (`end` when the line is shorter).
fn grapheme_offset(text: &str, start: usize, end: usize, count: usize) -> usize {
    text[start..end].grapheme_indices(true).nth(count).map_or(end, |(index, _)| start + index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str) -> EditBuffer {
        let mut buffer = EditBuffer::new();
        buffer.set_text(text);
        buffer
    }

    #[test]
    fn insert_and_backspace_keep_turkish_characters_whole() {
        let mut buffer = EditBuffer::new();
        buffer.insert("İğüşöç ıI");
        assert_eq!(buffer.text(), "İğüşöç ıI");
        assert_eq!(buffer.caret(), "İğüşöç ıI".len());

        buffer.backspace();
        buffer.backspace();
        assert_eq!(buffer.text(), "İğüşöç ");

        buffer.backspace();
        assert_eq!(buffer.text(), "İğüşöç");
    }

    #[test]
    fn selection_replacement_replaces_the_whole_selection() {
        let mut buffer = buffer("hello world");
        buffer.select_range(6..11);
        assert_eq!(buffer.selected_text(), "world");
        buffer.insert("there");
        assert_eq!(buffer.text(), "hello there");
        assert_eq!(buffer.caret(), "hello there".len());
        assert!(buffer.selection().is_empty());
    }

    #[test]
    fn word_navigation_crosses_punctuation_and_newlines() {
        let mut buffer = buffer("one, two\nthree! four");
        buffer.move_to(0, false);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 3);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 8);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 14);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 20);
        buffer.word_left(false);
        assert_eq!(buffer.caret(), 16);
        buffer.word_right(true);
        assert_eq!(buffer.caret(), 20);
        assert_eq!(buffer.selected_text(), "four");
    }

    #[test]
    fn line_and_vertical_movement_track_the_column() {
        let mut buffer = buffer("abc\ndefgh\nij");
        buffer.move_to(2, false);
        buffer.move_down(false);
        assert_eq!(buffer.caret(), 6);
        buffer.move_down(false);
        assert_eq!(buffer.caret(), 12);
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 6);
        buffer.move_line_start(false);
        assert_eq!(buffer.caret(), 4);
        buffer.move_line_end(false);
        assert_eq!(buffer.caret(), 9);
        buffer.move_home(false);
        assert_eq!(buffer.caret(), 0);
        buffer.move_end(false);
        assert_eq!(buffer.caret(), buffer.text().len());
    }

    #[test]
    fn up_from_the_first_line_goes_to_the_document_start() {
        let mut buffer = buffer("abc\ndef");
        buffer.move_to(5, false);
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 1);
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 0);
    }

    #[test]
    fn delete_words_remove_to_the_next_boundary() {
        let mut buffer = buffer("alpha beta gamma");
        buffer.move_to(11, false);
        buffer.delete_word_left();
        assert_eq!(buffer.text(), "alpha gamma");
        assert_eq!(buffer.caret(), 6);

        buffer.move_to(0, false);
        buffer.delete_word_right();
        assert_eq!(buffer.text(), " gamma");
        assert_eq!(buffer.caret(), 0);
    }

    #[test]
    fn consecutive_characters_coalesce_into_one_undo_step() {
        let mut buffer = EditBuffer::new();
        buffer.insert("a");
        buffer.insert("b");
        buffer.insert("c");
        assert_eq!(buffer.text(), "abc");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "abc");
        assert!(buffer.can_undo());
        assert!(!buffer.can_redo());
    }

    #[test]
    fn separate_edits_become_separate_undo_steps() {
        let mut buffer = EditBuffer::new();
        buffer.insert("a");
        buffer.newline();
        buffer.insert("b");
        buffer.insert("c");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "a\n");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "a");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
        assert!(!buffer.undo());
    }

    #[test]
    fn multi_character_insert_is_one_undo_step() {
        let mut buffer = EditBuffer::new();
        buffer.insert("hello");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn selection_replacement_is_undoable() {
        let mut buffer = buffer("hello world");
        buffer.select_range(6..11);
        buffer.insert("there");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "hello world");
    }

    #[test]
    fn mention_queries_follow_the_caret() {
        let mut buffer = buffer("hello @ali");
        assert_eq!(buffer.mention_query(), Some(('@', "ali".to_string())));
        buffer.move_to(9, false);
        assert_eq!(buffer.mention_query(), Some(('@', "al".to_string())));
        buffer.move_to(7, false);
        assert_eq!(buffer.mention_query(), Some(('@', "".to_string())));
        buffer.move_to(5, false);
        assert_eq!(buffer.mention_query(), None);
        buffer.move_to(16, false);
        assert_eq!(buffer.mention_query(), Some(('@', "ali".to_string())));
    }

    #[test]
    fn skill_mentions_use_the_dollar_trigger() {
        let mut buffer = buffer("use $rev");
        assert_eq!(buffer.mention_query(), Some(('$', "rev".to_string())));
        buffer.set_text("costs 5$");
        assert_eq!(buffer.mention_query(), None);
    }

    #[test]
    fn mention_queries_include_paths() {
        let buffer = buffer("read @~/Documents/notes.md");
        assert_eq!(buffer.mention_query(), Some(('@', "~/Documents/notes.md".to_string())));
    }

    #[test]
    fn mention_query_ignores_email_addresses_and_new_lines() {
        let mut buffer = buffer("mail a@b");
        assert_eq!(buffer.mention_query(), None);
        buffer.set_text("hello\n@ış");
        assert_eq!(buffer.mention_query(), Some(('@', "ış".to_string())));
    }

    #[test]
    fn replace_mention_swaps_the_query_for_a_name() {
        let mut buffer = buffer("say @ali");
        assert!(buffer.replace_mention("Alice "));
        assert_eq!(buffer.text(), "say Alice ");
        assert_eq!(buffer.caret(), "say Alice ".len());
        assert!(!buffer.replace_mention("Bob"));
    }

    #[test]
    fn replace_mention_can_remove_or_continue_the_mention() {
        let mut buffer = buffer("open @~/Doc");
        assert!(buffer.replace_mention("@~/Documents/"));
        assert_eq!(buffer.mention_query(), Some(('@', "~/Documents/".to_string())));
        assert!(buffer.replace_mention(""));
        assert_eq!(buffer.text(), "open ");
        assert_eq!(buffer.mention_query(), None);
    }

    #[test]
    fn set_text_resets_history_and_places_the_caret_at_the_end() {
        let mut buffer = EditBuffer::new();
        buffer.insert("old");
        buffer.set_text("new");
        assert_eq!(buffer.caret(), 3);
        assert!(!buffer.undo());
        assert!(!buffer.redo());
    }

    #[test]
    fn selection_grows_and_collapses_without_losing_the_anchor() {
        let mut buffer = buffer("abcdef");
        buffer.move_to(1, false);
        buffer.move_right(true);
        buffer.move_right(true);
        assert_eq!(buffer.selected_text(), "bc");
        buffer.move_left(false);
        assert_eq!(buffer.caret(), 1);
        assert!(buffer.selection().is_empty());
    }

    #[test]
    fn word_selection_at_a_position_selects_the_word() {
        let mut buffer = buffer("alpha beta");
        buffer.select_word_at(8);
        assert_eq!(buffer.selected_text(), "beta");
        buffer.select_word_at(4);
        assert_eq!(buffer.selected_text(), "alpha");
    }

    #[test]
    fn word_selection_on_punctuation_selects_one_character() {
        let mut buffer = buffer("one, two");
        buffer.select_word_at(3);
        assert_eq!(buffer.selected_text(), ",");
    }

    #[test]
    fn undo_restores_boundaries_after_multibyte_edits() {
        let mut buffer = buffer("ım");
        buffer.move_to(buffer.text().len(), false);
        buffer.insert("ğ");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "ım");
        assert_eq!(buffer.caret(), "ım".len());
    }

    // ---------- grapheme clusters ----------

    const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";
    const FLAG: &str = "🇹🇷";
    const E_ACUTE: &str = "e\u{301}";

    #[test]
    fn the_caret_steps_over_whole_grapheme_clusters() {
        let text = format!("a{FAMILY}b{FLAG}{E_ACUTE}");
        let mut buffer = buffer(&text);
        buffer.move_to(0, false);
        buffer.move_right(false);
        assert_eq!(buffer.caret(), 1);
        buffer.move_right(false);
        assert_eq!(buffer.caret(), 1 + FAMILY.len());
        buffer.move_right(false);
        buffer.move_right(false);
        assert_eq!(buffer.caret(), 2 + FAMILY.len() + FLAG.len());
        buffer.move_right(false);
        assert_eq!(buffer.caret(), text.len());
        buffer.move_left(false);
        assert_eq!(buffer.caret(), text.len() - E_ACUTE.len());
    }

    #[test]
    fn backspace_and_delete_remove_whole_clusters() {
        let mut b = buffer(&format!("x{FAMILY}"));
        b.backspace();
        assert_eq!(b.text(), "x");
        let mut b = buffer_at(&format!("{FLAG}y"), 0);
        b.delete();
        assert_eq!(b.text(), "y");
        let mut b = buffer(&format!("caf{E_ACUTE}"));
        b.backspace();
        assert_eq!(b.text(), "caf");
    }

    #[test]
    fn offsets_inside_a_cluster_snap_to_its_start() {
        let text = format!("a{FAMILY}");
        let mut buffer = buffer(&text);
        // An offset inside the family (after the first person, on the joiner) lands before it.
        buffer.move_to(1 + "👨".len(), false);
        assert_eq!(buffer.caret(), 1);
        buffer.select_range(2..text.len());
        assert_eq!(buffer.selection(), 1..text.len());
    }

    #[test]
    fn a_cluster_with_a_combining_mark_belongs_to_its_word() {
        let mut buffer = buffer(&format!("caf{E_ACUTE} au lait"));
        buffer.move_to(0, false);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 3 + E_ACUTE.len());
        buffer.select_word_at(1);
        assert_eq!(buffer.selected_text(), format!("caf{E_ACUTE}"));
    }

    #[test]
    fn emoji_separate_words_like_punctuation() {
        let mut buffer = buffer_at("hi👋there", 0);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), 2);
        buffer.word_right(false);
        assert_eq!(buffer.caret(), "hi👋there".len());
        buffer.select_word_at(2);
        assert_eq!(buffer.selected_text(), "👋");
    }

    // ---------- words in Turkish ----------

    #[test]
    fn turkish_letters_are_word_characters() {
        let text = "çığır öğüş İŞÇİ";
        let mut buffer = buffer_at(text, 0);
        buffer.word_right(false);
        assert_eq!(&text[..buffer.caret()], "çığır");
        buffer.word_right(false);
        assert_eq!(&text[..buffer.caret()], "çığır öğüş");
        buffer.word_right(true);
        assert_eq!(buffer.selected_text(), " İŞÇİ");
        buffer.move_end(false);
        buffer.word_left(false);
        assert_eq!(&text[buffer.caret()..], "İŞÇİ");
        buffer.select_word_at(3);
        assert_eq!(buffer.selected_text(), "çığır");
    }

    #[test]
    fn an_apostrophe_splits_a_suffix_off_a_name() {
        let mut buffer = buffer("İstanbul'da şu_an");
        buffer.delete_word_left();
        assert_eq!(buffer.text(), "İstanbul'da ");
        buffer.delete_word_left();
        assert_eq!(buffer.text(), "İstanbul'");
        buffer.delete_word_left();
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn delete_word_right_takes_the_gap_and_the_next_word() {
        let mut buffer = buffer_at("ağaç, gölge", "ağaç".len());
        buffer.delete_word_right();
        assert_eq!(buffer.text(), "ağaç");
    }

    #[test]
    fn select_line_at_takes_the_line_under_the_offset() {
        let mut buffer = buffer("bir\niki üç\ndört");
        buffer.select_line_at(6);
        assert_eq!(buffer.selected_text(), "iki üç");
        buffer.select_line_at(0);
        assert_eq!(buffer.selected_text(), "bir");
        buffer.select_line_at(buffer.text().len());
        assert_eq!(buffer.selected_text(), "dört");
    }

    #[test]
    fn vertical_movement_counts_clusters_not_bytes() {
        let mut buffer = buffer(&format!("{FAMILY}{FAMILY}x\nabcd"));
        buffer.move_to(2 * FAMILY.len(), false);
        buffer.move_down(false);
        let second = 2 * FAMILY.len() + 2;
        assert_eq!(buffer.caret(), second + 2);
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 2 * FAMILY.len());
    }

    // ---------- undo grouping ----------

    fn type_chars(buffer: &mut EditBuffer, text: &str) {
        for ch in text.chars() {
            buffer.insert(&ch.to_string());
        }
    }

    #[test]
    fn typing_groups_by_word() {
        let mut buffer = EditBuffer::new();
        type_chars(&mut buffer, "merhaba dünya");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "merhaba ");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
        assert!(buffer.redo());
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "merhaba dünya");
    }

    #[test]
    fn a_run_of_backspaces_is_one_step() {
        let mut buffer = EditBuffer::new();
        type_chars(&mut buffer, "abc");
        buffer.backspace();
        buffer.backspace();
        assert_eq!(buffer.text(), "a");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "abc");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn moving_the_caret_ends_a_group() {
        let mut buffer = EditBuffer::new();
        type_chars(&mut buffer, "ab");
        buffer.move_left(false);
        type_chars(&mut buffer, "x");
        assert_eq!(buffer.text(), "axb");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "ab");
    }

    #[test]
    fn undo_brings_the_selection_back() {
        let mut buffer = buffer("hello world");
        buffer.select_range(6..11);
        buffer.insert("x");
        assert!(buffer.undo());
        assert_eq!(buffer.selected_text(), "world");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "hello x");
        assert_eq!(buffer.caret(), 7);
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut buffer = EditBuffer::new();
        type_chars(&mut buffer, "a");
        buffer.undo();
        assert!(buffer.can_redo());
        type_chars(&mut buffer, "b");
        assert!(!buffer.can_redo());
    }

    #[test]
    fn a_composition_is_one_undo_step() {
        let mut buffer = buffer("x");
        let r = buffer.compose(1..1, "k");
        let r = buffer.compose(r, "ka");
        let r = buffer.compose(r, "か");
        assert_eq!(r, 1..1 + "か".len());
        assert_eq!(buffer.text(), "xか");
        buffer.break_group();
        type_chars(&mut buffer, "!");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "xか");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "x");
    }

    #[test]
    fn history_is_bounded() {
        let mut buffer = EditBuffer::new();
        for _ in 0..HISTORY + 20 {
            buffer.newline();
        }
        let mut steps = 0;
        while buffer.undo() {
            steps += 1;
        }
        assert_eq!(steps, HISTORY);
    }

    // ---------- max length ----------

    #[test]
    fn max_chars_cuts_what_comes_in() {
        let mut buffer = EditBuffer::new();
        buffer.set_max_chars(Some(5));
        type_chars(&mut buffer, "abcdefg");
        assert_eq!(buffer.text(), "abcde");
        buffer.select_range(1..3);
        buffer.insert("XYZW");
        assert_eq!(buffer.text(), "aXYde");
        // A cluster that does not fit whole is left out.
        buffer.set_text("a");
        buffer.set_max_chars(Some(3));
        buffer.insert(FAMILY);
        assert_eq!(buffer.text(), "a");
        buffer.insert("ğü");
        assert_eq!(buffer.text(), "ağü");
    }

    #[test]
    fn max_chars_keeps_host_text_whole() {
        let mut buffer = EditBuffer::new();
        buffer.set_max_chars(Some(2));
        buffer.set_text("longer");
        assert_eq!(buffer.text(), "longer");
        buffer.backspace();
        assert_eq!(buffer.text(), "longe");
    }

    // ---------- commands, policies and the clipboard ----------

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

    fn run(buffer: &mut EditBuffer, clip: &mut Mock, policy: Policy, commands: &[Command]) -> bool {
        let mut changed = false;
        for c in commands {
            changed |= buffer.apply(c, &policy, clip);
        }
        changed
    }

    #[test]
    fn every_motion_moves_and_selects() {
        use Motion::*;
        let mut clip = Mock::default();
        let p = Policy::default();
        let text = "bir iki\nüç dört";
        let mut b = buffer_at(text, 5);
        let cases: &[(Motion, usize)] = &[
            (Left, 4),
            (Right, 6),
            (WordLeft, 4),
            (WordRight, 7),
            (LineStart, 0),
            (LineEnd, 7),
            (DocStart, 0),
            (DocEnd, text.len()),
            (Down, 8 + "üç dö".len()),
            (Up, 0),
        ];
        for (motion, want) in cases {
            b.move_to(5, false);
            assert!(!b.apply(&Command::Move(*motion), &p, &mut clip));
            assert_eq!(b.caret(), *want, "{motion:?}");
            assert!(b.selection().is_empty());
            b.move_to(5, false);
            b.apply(&Command::Select(*motion), &p, &mut clip);
            assert_eq!(b.caret(), *want, "select {motion:?}");
            assert_eq!(b.selection(), 5.min(*want)..5.max(*want));
        }
    }

    #[test]
    fn shift_selection_grows_from_the_anchor_across_motions() {
        let mut clip = Mock::default();
        let p = Policy::default();
        let mut b = buffer_at("alpha beta gamma", 6);
        run(&mut b, &mut clip, p, &[Command::Select(Motion::WordRight), Command::Select(Motion::LineEnd)]);
        assert_eq!(b.selected_text(), "beta gamma");
        run(&mut b, &mut clip, p, &[Command::Select(Motion::DocStart)]);
        assert_eq!(b.selected_text(), "alpha ");
        assert!(b.selection_reversed());
        run(&mut b, &mut clip, p, &[Command::Move(Motion::Right)]);
        assert_eq!(b.caret(), 6);
    }

    #[test]
    fn select_all_then_type_replaces_everything() {
        let mut clip = Mock::default();
        let mut b = buffer("eski metin");
        assert!(run(&mut b, &mut clip, Policy::default(), &[Command::SelectAll, Command::Type("yeni".into())]));
        assert_eq!(b.text(), "yeni");
    }

    #[test]
    fn copy_cut_and_paste_go_through_the_clipboard() {
        let mut clip = Mock::default();
        let p = Policy::default();
        let mut b = buffer("kopya kağıt");
        b.select_range(0..5);
        assert!(!b.apply(&Command::Copy, &p, &mut clip));
        assert_eq!(clip.0.as_deref(), Some("kopya"));
        b.select_range(6..b.text().len());
        assert!(b.apply(&Command::Cut, &p, &mut clip));
        assert_eq!(clip.0.as_deref(), Some("kağıt"));
        assert_eq!(b.text(), "kopya ");
        assert!(b.apply(&Command::Paste, &p, &mut clip));
        assert!(b.apply(&Command::Paste, &p, &mut clip));
        assert_eq!(b.text(), "kopya kağıtkağıt");
        // Each paste is its own step.
        b.undo();
        assert_eq!(b.text(), "kopya kağıt");
        // An empty selection copies and cuts nothing.
        clip.0 = Some("keep".into());
        b.move_to(0, false);
        assert!(!b.apply(&Command::Cut, &p, &mut clip));
        assert_eq!(clip.0.as_deref(), Some("keep"));
    }

    #[test]
    fn paste_with_nothing_on_the_clipboard_changes_nothing() {
        let mut clip = Mock::default();
        let mut b = buffer("x");
        assert!(!b.apply(&Command::Paste, &Policy::default(), &mut clip));
        assert_eq!(b.text(), "x");
    }

    #[test]
    fn a_masked_field_never_gives_its_text_away() {
        let mut clip = Mock(Some("before".into()));
        let p = Policy { masked: true, ..Policy::default() };
        let mut b = buffer("şifre");
        b.select_all();
        assert!(!b.apply(&Command::Copy, &p, &mut clip));
        assert!(!b.apply(&Command::Cut, &p, &mut clip));
        assert_eq!(clip.0.as_deref(), Some("before"));
        assert_eq!(b.text(), "şifre");
        // It still takes a paste.
        assert!(b.apply(&Command::Paste, &p, &mut clip));
        assert_eq!(b.text(), "before");
    }

    #[test]
    fn a_read_only_field_selects_and_copies_but_never_changes() {
        let mut clip = Mock(Some("in".into()));
        let p = Policy { read_only: true, ..Policy::default() };
        let mut b = buffer("salt okunur");
        let edits = [
            Command::Backspace,
            Command::Delete,
            Command::DeleteWordLeft,
            Command::DeleteWordRight,
            Command::Cut,
            Command::Paste,
            Command::Newline,
            Command::Tab,
            Command::Type("x".into()),
            Command::Undo,
            Command::Redo,
        ];
        b.select_all();
        for c in &edits {
            assert!(!b.apply(c, &p, &mut clip), "{c:?}");
        }
        assert_eq!(b.text(), "salt okunur");
        b.apply(&Command::SelectAll, &p, &mut clip);
        b.apply(&Command::Copy, &p, &mut clip);
        assert_eq!(clip.0.as_deref(), Some("salt okunur"));
        b.apply(&Command::Move(Motion::DocStart), &p, &mut clip);
        assert_eq!(b.caret(), 0);
    }

    #[test]
    fn a_single_line_field_keeps_one_line() {
        let mut clip = Mock(Some("a\r\nb\rc\n".into()));
        let p = Policy { single_line: true, ..Policy::default() };
        let mut b = EditBuffer::new();
        assert!(!b.apply(&Command::Newline, &p, &mut clip));
        assert!(b.apply(&Command::Paste, &p, &mut clip));
        assert_eq!(b.text(), "a b c");
        assert!(b.apply(&Command::Type("\nd".into()), &p, &mut clip));
        assert_eq!(b.text(), "a b c d");
    }

    #[test]
    fn a_multi_line_field_normalizes_pasted_line_ends() {
        let mut clip = Mock(Some("a\r\nb\rc".into()));
        let mut b = EditBuffer::new();
        b.apply(&Command::Paste, &Policy::default(), &mut clip);
        assert_eq!(b.text(), "a\nb\nc");
        b.apply(&Command::Newline, &Policy::default(), &mut clip);
        assert_eq!(b.text(), "a\nb\nc\n");
    }

    #[test]
    fn tab_types_only_where_allowed() {
        let mut clip = Mock::default();
        let mut b = EditBuffer::new();
        assert!(!b.apply(&Command::Tab, &Policy::default(), &mut clip));
        assert_eq!(b.text(), "");
        let p = Policy { tab_inserts: true, ..Policy::default() };
        assert!(b.apply(&Command::Tab, &p, &mut clip));
        assert_eq!(b.text(), "\t");
    }

    #[test]
    fn undo_and_redo_commands_report_changes() {
        let mut clip = Mock::default();
        let p = Policy::default();
        let mut b = EditBuffer::new();
        assert!(!b.apply(&Command::Undo, &p, &mut clip));
        b.apply(&Command::Type("a".into()), &p, &mut clip);
        assert!(b.apply(&Command::Undo, &p, &mut clip));
        assert!(b.apply(&Command::Redo, &p, &mut clip));
        assert!(!b.apply(&Command::Redo, &p, &mut clip));
        assert_eq!(b.text(), "a");
    }

    #[test]
    fn word_deletion_commands_take_a_selection_first() {
        let mut clip = Mock::default();
        let p = Policy::default();
        let mut b = buffer("one two three");
        b.select_range(4..7);
        assert!(b.apply(&Command::DeleteWordLeft, &p, &mut clip));
        assert_eq!(b.text(), "one  three");
        b.select_range(0..3);
        assert!(b.apply(&Command::DeleteWordRight, &p, &mut clip));
        assert_eq!(b.text(), "  three");
    }

    fn buffer_at(text: &str, caret: usize) -> EditBuffer {
        let mut b = buffer(text);
        b.move_to(caret, false);
        b
    }
}
