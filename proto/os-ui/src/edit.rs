//! Pure text-editing state for the shared multi-line input.
//!
//! The buffer keeps its caret, selection, undo history and mention query without depending on
//! GPUI, so every editing rule can be unit tested. Offsets are UTF-8 byte offsets and always sit
//! on character boundaries.

use std::ops::Range;

struct Snapshot {
    text: String,
    caret: usize,
}

/// A text buffer with a caret, a selection anchor and a coalescing undo history.
pub struct EditBuffer {
    text: String,
    caret: usize,
    anchor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    coalesce: bool,
}

impl Default for EditBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl EditBuffer {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            caret: 0,
            anchor: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            coalesce: false,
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

    /// Replace the whole document and put the caret at its end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.coalesce = false;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.coalesce = false;
    }

    pub fn select_range(&mut self, range: Range<usize>) {
        self.anchor = self.boundary(range.start.min(self.text.len()));
        self.caret = self.boundary(range.end.min(self.text.len()));
        self.coalesce = false;
    }

    /// Move the caret, or extend the selection when `extend` is true.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.boundary(offset.min(self.text.len()));
        self.caret = offset;
        if !extend {
            self.anchor = offset;
        }
        self.coalesce = false;
    }

    /// Replace `range` with `new_text` as one undoable edit.
    pub fn replace_range(&mut self, range: Range<usize>, new_text: &str) {
        let start = self.boundary(range.start.min(self.text.len()));
        let end = self.boundary(range.end.min(self.text.len()));
        let (start, end) = (start.min(end), start.max(end));
        if start == end && new_text.is_empty() {
            return;
        }
        self.begin_edit(false);
        self.text.replace_range(start..end, new_text);
        self.caret = start + new_text.len();
        self.anchor = self.caret;
        self.coalesce = false;
    }

    pub fn insert(&mut self, new_text: &str) {
        if new_text.is_empty() {
            return;
        }
        let selection = self.selection();
        let single = selection.is_empty()
            && !new_text.contains('\n')
            && new_text.chars().count() == 1;
        self.begin_edit(single);
        self.text.replace_range(selection.clone(), new_text);
        self.caret = selection.start + new_text.len();
        self.anchor = self.caret;
        self.coalesce = single;
    }

    pub fn newline(&mut self) {
        self.insert("\n");
    }

    pub fn backspace(&mut self) {
        let selection = self.selection();
        let (start, end) = if selection.is_empty() {
            let start = self.previous_boundary(self.caret);
            if start == self.caret {
                return;
            }
            (start, self.caret)
        } else {
            (selection.start, selection.end)
        };
        self.begin_edit(false);
        self.text.replace_range(start..end, "");
        self.caret = start;
        self.anchor = start;
        self.coalesce = false;
    }

    pub fn delete(&mut self) {
        let selection = self.selection();
        let (start, end) = if selection.is_empty() {
            let end = self.next_boundary(self.caret);
            if end == self.caret {
                return;
            }
            (self.caret, end)
        } else {
            (selection.start, selection.end)
        };
        self.begin_edit(false);
        self.text.replace_range(start..end, "");
        self.caret = start;
        self.anchor = start;
        self.coalesce = false;
    }

    pub fn delete_word_left(&mut self) {
        let selection = self.selection();
        if !selection.is_empty() {
            self.begin_edit(false);
            self.text.replace_range(selection.clone(), "");
            self.caret = selection.start;
            self.anchor = selection.start;
            self.coalesce = false;
            return;
        }
        let start = self.word_start(self.caret);
        if start == self.caret {
            return;
        }
        self.begin_edit(false);
        self.text.replace_range(start..self.caret, "");
        self.caret = start;
        self.anchor = start;
        self.coalesce = false;
    }

    pub fn delete_word_right(&mut self) {
        let selection = self.selection();
        if !selection.is_empty() {
            self.begin_edit(false);
            self.text.replace_range(selection.clone(), "");
            self.caret = selection.start;
            self.anchor = selection.start;
            self.coalesce = false;
            return;
        }
        let end = self.word_end(self.caret);
        if end == self.caret {
            return;
        }
        self.begin_edit(false);
        self.text.replace_range(self.caret..end, "");
        self.anchor = self.caret;
        self.coalesce = false;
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

    pub fn move_home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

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

        if target.is_empty() || !self.text[target.clone()].chars().all(is_word_char) {
            self.anchor = target.start;
            self.caret = target.end;
            self.coalesce = false;
            return;
        }

        let mut start = target.start;
        while start > 0 {
            let previous = self.previous_boundary(start);
            if self.text[previous..start].chars().all(is_word_char) {
                start = previous;
            } else {
                break;
            }
        }
        let mut end = target.end;
        while end < self.text.len() {
            let next = self.next_boundary(end);
            if self.text[end..next].chars().all(is_word_char) {
                end = next;
            } else {
                break;
            }
        }
        self.anchor = start;
        self.caret = end;
        self.coalesce = false;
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

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), caret: self.caret }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.caret = self.boundary(snapshot.caret.min(self.text.len()));
        self.anchor = self.caret;
        self.coalesce = false;
    }

    fn begin_edit(&mut self, coalesce: bool) {
        if !coalesce || !self.coalesce {
            self.undo.push(self.snapshot());
            self.redo.clear();
        }
        self.coalesce = coalesce;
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
        let column = self.text[self.line_start(self.caret)..self.caret].chars().count();
        let line_start = self.line_start(self.caret);
        let line_end = self.line_end(self.caret);
        if down {
            if line_end >= self.text.len() {
                return self.text.len();
            }
            let next_start = line_end + 1;
            let next_end = self.line_end(next_start);
            char_offset(&self.text, next_start, next_end, column)
        } else if line_start == 0 {
            0
        } else {
            let previous_end = line_start - 1;
            let previous_start = self.line_start(previous_end);
            char_offset(&self.text, previous_start, previous_end, column)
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
            if self.text[previous..position].chars().all(is_word_char) {
                break;
            }
            position = previous;
        }
        while position > 0 {
            let previous = self.previous_boundary(position);
            if self.text[previous..position].chars().any(is_word_char) {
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
            if self.text[position..next].chars().all(is_word_char) {
                break;
            }
            position = next;
        }
        while position < self.text.len() {
            let next = self.next_boundary(position);
            if self.text[position..next].chars().any(is_word_char) {
                position = next;
            } else {
                break;
            }
        }
        position
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .char_indices()
            .nth(1)
            .map_or(self.text.len(), |(index, _)| offset + index)
    }

    fn boundary(&self, offset: usize) -> usize {
        if offset >= self.text.len() {
            return self.text.len();
        }
        if self.text.is_char_boundary(offset) {
            return offset;
        }
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric()
}

/// Characters that start a mention at the beginning of a word.
pub const MENTION_TRIGGERS: [char; 2] = ['@', '$'];

/// Word characters plus the ones a path needs (`~/Documents/notes.md`).
fn is_mention_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '~')
}

fn char_offset(text: &str, start: usize, end: usize, count: usize) -> usize {
    text[start..end]
        .char_indices()
        .nth(count)
        .map_or(end, |(index, _)| start + index)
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
}
