//! One line of text being edited. It knows nothing of keys or of how it looks.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Field {
    text: String,
    /// Both are places in the text in bytes, always between two clusters.
    cursor: usize,
    /// The other end of the selection.
    anchor: usize,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The same with a dot for each character, which tells nothing but how many there are.
    pub fn masked(&self) -> Self {
        const DOT: &str = "•";
        let at = |place: usize| self.text[..place].graphemes(true).count() * DOT.len();
        Self { text: DOT.repeat(self.text.graphemes(true).count()), cursor: at(self.cursor), anchor: at(self.anchor) }
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    fn target(&self, to: Move) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        match to {
            Move::Left => before.grapheme_indices(true).next_back().map_or(0, |g| g.0),
            Move::Right => self.cursor + after.graphemes(true).next().map_or(0, str::len),
            Move::WordLeft => before.unicode_word_indices().next_back().map_or(0, |w| w.0),
            Move::WordRight => self.cursor + after.unicode_word_indices().next().map_or(after.len(), |(i, w)| i + w.len()),
            Move::Start => 0,
            Move::End => self.text.len(),
        }
    }

    pub fn go(&mut self, to: Move, extend: bool) {
        let selection = self.selection();
        // The first step out of a selection only ends it.
        self.cursor = match to {
            Move::Left if !extend && !selection.is_empty() => selection.start,
            Move::Right if !extend && !selection.is_empty() => selection.end,
            _ => self.target(to),
        };
        if !extend {
            self.anchor = self.cursor;
        }
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.cursor) = (0, self.text.len());
    }

    /// Puts text in the place of the selection. It stays one line.
    pub fn insert(&mut self, text: &str) {
        let text: String = text.trim_end_matches(['\r', '\n']).chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let selection = self.selection();
        self.cursor = selection.start + text.len();
        self.text.replace_range(selection, &text);
        // What was typed may join the character after it.
        while !self.text.is_empty() && self.cursor < self.text.len() && !self.text.grapheme_indices(true).any(|g| g.0 == self.cursor) {
            self.cursor += self.text[self.cursor..].chars().next().map_or(1, char::len_utf8);
        }
        self.anchor = self.cursor;
    }

    /// Deletes the selection, or else from the cursor to a place.
    pub fn delete(&mut self, to: Move) {
        if self.selection().is_empty() {
            self.cursor = self.target(to);
        }
        self.insert("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> Field {
        let mut f = Field::default();
        f.insert(text);
        f
    }

    #[test]
    fn a_masked_line_has_the_same_length_and_places_and_nothing_else() {
        let mut f = field("ae\u{301}👩‍💻b");
        f.go(Move::Left, false);
        f.go(Move::Left, true);
        let masked = f.masked();
        assert_eq!((masked.text(), masked.selected(), masked.cursor()), ("••••", "•", 6));
    }

    #[test]
    fn typing_moving_and_deleting_go_by_whole_characters() {
        let mut f = field("ae\u{301}👩‍💻b");
        f.go(Move::Left, false);
        f.delete(Move::Left);
        assert_eq!(f.text(), "ae\u{301}b");
        f.delete(Move::Left);
        assert_eq!((f.text(), f.cursor()), ("ab", 1));
        f.delete(Move::Right);
        f.delete(Move::Right);
        assert_eq!(f.text(), "a");
        // An accent joins the letter before it, and the cursor stays after both.
        f.insert("e");
        f.insert("\u{301}");
        f.delete(Move::Left);
        assert_eq!(f.text(), "a");
    }

    #[test]
    fn words_and_selections() {
        let mut f = field("split the pane");
        f.go(Move::WordLeft, true);
        assert_eq!(f.selected(), "pane");
        f.insert("tab");
        assert_eq!(f.text(), "split the tab");
        f.delete(Move::WordLeft);
        f.delete(Move::WordLeft);
        assert_eq!(f.text(), "split ");
        f.go(Move::Start, false);
        f.go(Move::WordRight, true);
        f.go(Move::Left, false);
        assert_eq!((f.cursor(), f.selected()), (0, ""));
        f.select_all();
        f.delete(Move::Left);
        assert_eq!(f, Field::default());
    }

    #[test]
    fn it_stays_one_line() {
        assert_eq!(field("one\ntwo\r\n").text(), "one two");
    }
}
