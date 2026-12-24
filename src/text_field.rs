//! One editable line of text, with the ranges an input method needs.
//!
//! Offsets are bytes unless a name says `utf16`, which is how the systems count.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug)]
pub enum Move {
    Left,
    Right,
    Start,
    End,
}

#[derive(Default)]
pub struct TextField {
    text: String,
    /// Where the selection began; equal to `caret` without one.
    anchor: usize,
    caret: usize,
    /// Text that an input method is still composing.
    marked: Option<Range<usize>>,
}

impl TextField {
    pub fn new(text: &str, selected: Range<usize>) -> Self {
        Self {
            text: text.to_owned(),
            anchor: selected.start,
            caret: selected.end,
            marked: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn is_reversed(&self) -> bool {
        self.caret < self.anchor
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    pub fn place(&mut self, caret: usize, extend: bool) {
        self.caret = caret;
        if !extend {
            self.anchor = caret;
        }
    }

    pub fn step(&mut self, to: Move, extend: bool) {
        let selection = self.selection();
        let caret = match to {
            Move::Left if !extend && !selection.is_empty() => selection.start,
            Move::Right if !extend && !selection.is_empty() => selection.end,
            Move::Left => self.before(self.caret),
            Move::Right => self.after(self.caret),
            Move::Start => 0,
            Move::End => self.text.len(),
        };
        self.place(caret, extend);
    }

    /// Removes the selection, or the character next to the caret.
    pub fn delete(&mut self, backwards: bool) {
        let mut range = self.selection();
        if range.is_empty() {
            if backwards {
                range.start = self.before(range.start);
            } else {
                range.end = self.after(range.end);
            }
        }
        self.splice(range, "");
        self.marked = None;
    }

    /// Replaces `range`, or else what is being composed, or the selection.
    pub fn replace(&mut self, range: Option<Range<usize>>, text: &str) {
        self.splice(self.target(range), text);
        self.marked = None;
    }

    /// Like [`Self::replace`] for text that is still being composed. `selected`
    /// counts UTF-16 units from the start of the new text.
    pub fn compose(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) {
        let start = self.target(range.clone()).start;
        let length = self.splice(self.target(range), text);
        self.marked = (length > 0).then_some(start..start + length);
        if let Some(selected) = selected {
            let offset = self.to_utf16(start);
            let inside = |at: usize| self.at_utf16(offset + at).min(start + length);
            (self.anchor, self.caret) = (inside(selected.start), inside(selected.end));
        }
    }

    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    pub fn at_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        self.text
            .char_indices()
            .find(|(_, char)| {
                let found = units >= offset;
                units += char.len_utf16();
                found
            })
            .map_or(self.text.len(), |(at, _)| at)
    }

    fn target(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }

    /// Returns how many bytes went in: a single line holds no line breaks.
    fn splice(&mut self, range: Range<usize>, text: &str) -> usize {
        let text: String = text.chars().filter(|char| !char.is_control()).collect();
        self.text.replace_range(range.clone(), &text);
        self.place(range.start + text.len(), false);
        text.len()
    }

    fn before(&self, offset: usize) -> usize {
        self.text[..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn after(&self, offset: usize) -> usize {
        self.text[offset..]
            .graphemes(true)
            .next()
            .map_or(offset, |next| offset + next.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_moves_by_what_people_see_as_one_character() {
        let mut field = TextField::new("a👨‍👩‍👧é.png", 0..0);
        field.step(Move::Right, false);
        field.step(Move::Right, false);
        assert_eq!(&field.text()[..field.caret()], "a👨‍👩‍👧");
        field.delete(true);
        assert_eq!(field.text(), "aé.png");
        field.delete(false);
        assert_eq!(field.text(), "a.png");
        field.step(Move::End, true);
        assert_eq!(field.selected_text(), ".png");
        field.step(Move::Left, false);
        assert_eq!(field.caret(), 1, "a move leaves the selection at its edge");
        field.select_all();
        field.replace(None, "x\ny\t");
        assert_eq!(field.text(), "xy");
        field.step(Move::Start, false);
        field.delete(true);
        assert_eq!(field.text(), "xy");
    }

    #[test]
    fn composed_text_is_replaced_until_it_is_final() {
        let mut field = TextField::new("😀.png", 4..4);
        field.compose(None, "ni", Some(2..2));
        assert_eq!(field.marked(), Some(4..6));
        field.compose(None, "ni hao", Some(1..3));
        assert_eq!(field.text(), "😀ni hao.png");
        assert_eq!(field.selection(), 5..7);
        field.replace(None, "你好");
        assert_eq!(field.text(), "😀你好.png");
        assert_eq!(field.marked(), None);
        assert_eq!(field.caret(), 10);
        assert_eq!(field.to_utf16(10), 4);
        assert_eq!(field.at_utf16(4), 10);
        assert_eq!(field.at_utf16(99), field.text().len());
        field.compose(None, "", None);
        assert_eq!(field.marked(), None);
    }
}
