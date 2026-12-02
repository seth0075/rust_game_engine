//! The editable string behind a text input widget.
//!
//! The cursor is a *character* index, not a byte index, because Rust strings
//! are UTF-8 and a character can be several bytes long. Slicing a `String`
//! at a position that is not a character boundary panics, so every edit goes
//! through [`TextField::byte_index`].

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TextField {
    text: String,
    cursor: usize,
}

impl TextField {
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn len(&self) -> usize {
        self.text.chars().count()
    }

    // Byte offset of a character index (the end of the string if past it).
    fn byte_index(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(index, _)| index)
    }

    // The text before the cursor, for measuring where to draw the caret.
    pub(super) fn before_cursor(&self) -> &str {
        &self.text[..self.byte_index(self.cursor)]
    }

    pub(super) fn set_cursor(&mut self, cursor: usize) {
        self.cursor = cursor.min(self.len());
    }

    pub(super) fn set_text(&mut self, text: &str) {
        self.text = text.to_owned();
        self.cursor = self.len();
    }

    /// Inserts typed characters at the cursor, dropping control characters
    /// (newlines, backspace and so on, which arrive as text on some
    /// platforms) and anything beyond `max_len` characters. Returns whether
    /// the text changed.
    pub(super) fn insert(&mut self, typed: &str, max_len: Option<usize>) -> bool {
        let room = max_len.map_or(usize::MAX, |max| max.saturating_sub(self.len()));
        let accepted: String = typed
            .chars()
            .filter(|character| !character.is_control())
            .take(room)
            .collect();
        if accepted.is_empty() {
            return false;
        }
        let at = self.byte_index(self.cursor);
        self.text.insert_str(at, &accepted);
        self.cursor += accepted.chars().count();
        true
    }

    /// Deletes the character before the cursor.
    pub(super) fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        let at = self.byte_index(self.cursor);
        self.text.remove(at);
        true
    }

    /// Deletes the character after the cursor.
    pub(super) fn delete(&mut self) -> bool {
        if self.cursor >= self.len() {
            return false;
        }
        let at = self.byte_index(self.cursor);
        self.text.remove(at);
        true
    }

    pub(super) fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub(super) fn right(&mut self) {
        self.set_cursor(self.cursor + 1);
    }

    pub(super) fn home(&mut self) {
        self.cursor = 0;
    }

    pub(super) fn end(&mut self) {
        self.cursor = self.len();
    }
}
