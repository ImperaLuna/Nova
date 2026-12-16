use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editing {
    pub(crate) text: String,
    pub(crate) cursor: usize,
    pub(crate) anchor: usize,
    pub(crate) max_chars: usize,
    pub(crate) multiline: bool,
}

impl Editing {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn set(&mut self, text: &str) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.replace(0..0, text);
    }

    pub fn replace(&mut self, range: Range<usize>, new: &str) {
        let range = self.boundary(range.start)..self.boundary(range.end.max(range.start));
        let room = match self.max_chars {
            0 => usize::MAX,
            most => most.saturating_sub(self.text.chars().count() - self.text[range.clone()].chars().count()),
        };
        let multiline = self.multiline;
        let keeps = |character: &char| !character.is_control() || (multiline && matches!(character, '\n' | '\t'));
        let new: String = new.chars().filter(keeps).take(room).collect();
        self.text.replace_range(range.clone(), &new);
        self.cursor = range.start + new.len();
        self.anchor = self.cursor;
    }

    pub fn move_to(&mut self, to: usize, selecting: bool) {
        self.cursor = self.boundary(to);
        if !selecting {
            self.anchor = self.cursor;
        }
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = self.boundary(range.start);
        self.cursor = self.boundary(range.end);
    }

    pub fn press(&mut self, key: &str, selecting: bool, by_word: bool) -> bool {
        let selection = self.selection();
        let collapses = !selecting && !selection.is_empty();
        match key {
            "left" if collapses && !by_word => self.move_to(selection.start, false),
            "right" if collapses && !by_word => self.move_to(selection.end, false),
            "left" => self.move_to(self.before(by_word), selecting),
            "right" => self.move_to(self.after(by_word), selecting),
            "home" => self.move_to(0, selecting),
            "end" => self.move_to(self.text.len(), selecting),
            "backspace" | "delete" if !selection.is_empty() => self.replace(selection, ""),
            "backspace" => self.replace(self.before(by_word)..self.cursor, ""),
            "delete" => self.replace(self.cursor..self.after(by_word), ""),
            "a" if by_word => self.select(0..self.text.len()),
            _ => return false,
        }
        true
    }

    pub(crate) fn word_around(&self, at: usize) -> Range<usize> {
        let at = self.boundary(at);
        let Some(here) = self.text[at..].chars().next().filter(|character| *character != '\n') else {
            return at..at;
        };
        let same = |character: &char| *character != '\n' && kind(*character) == kind(here);
        let before: usize = self.text[..at].chars().rev().take_while(same).map(char::len_utf8).sum();
        let after: usize = self.text[at..].chars().take_while(same).map(char::len_utf8).sum();
        at - before..at + after
    }

    pub(crate) fn boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    pub(crate) fn before(&self, by_word: bool) -> usize {
        let mut characters = self.text[..self.cursor].char_indices().rev().peekable();
        if !by_word {
            return self.text[..self.cursor].grapheme_indices(true).next_back().map_or(0, |(at, _)| at);
        }
        while characters.next_if(|(_, character)| character.is_whitespace()).is_some() {}
        let mut start = characters.peek().map_or(0, |(at, character)| at + character.len_utf8());
        while let Some((at, _)) = characters.next_if(|(_, character)| !character.is_whitespace()) {
            start = at;
        }
        start
    }

    pub(crate) fn after(&self, by_word: bool) -> usize {
        let rest = &self.text[self.cursor..];
        let mut characters = rest.char_indices().peekable();
        if !by_word {
            return self.cursor + rest.graphemes(true).next().map_or(0, str::len);
        }
        while characters.next_if(|(_, character)| character.is_whitespace()).is_some() {}
        while characters.next_if(|(_, character)| !character.is_whitespace()).is_some() {}
        self.cursor + characters.peek().map_or(rest.len(), |(at, _)| *at)
    }

    pub(crate) fn utf16_at(&self, offset: usize) -> usize {
        self.text[..self.boundary(offset)].encode_utf16().count()
    }

    pub(crate) fn offset_at_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        for (at, character) in self.text.char_indices() {
            if units >= offset {
                return at;
            }
            units += character.len_utf16();
        }
        self.text.len()
    }

    pub(crate) fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_at_utf16(range.start)..self.offset_at_utf16(range.end)
    }
}

#[derive(PartialEq)]
enum Kind {
    Word,
    Space,
    Mark,
}

fn kind(character: char) -> Kind {
    match character {
        '_' => Kind::Word,
        _ if character.is_alphanumeric() => Kind::Word,
        _ if character.is_whitespace() => Kind::Space,
        _ => Kind::Mark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editing(text: &str) -> Editing {
        let mut editing = Editing::default();
        editing.set(text);
        editing
    }

    #[test]
    fn typing_goes_in_at_the_cursor_and_replaces_the_selection() {
        let mut field = editing("fire");
        field.replace(field.selection(), "fox");
        assert_eq!((field.text(), field.cursor), ("firefox", 7));
        field.select(0..4);
        field.replace(field.selection(), "water");
        assert_eq!((field.text(), field.selection()), ("waterfox", 5..5));
    }

    #[test]
    fn a_line_takes_no_control_characters_and_no_more_than_its_limit() {
        let mut field = Editing { max_chars: 5, ..Editing::default() };
        field.set("a\nb\tc");
        assert_eq!(field.text(), "abc");
        field.replace(3..3, "défg");
        assert_eq!(field.text(), "abcdé");
        field.select(0..field.text().len());
        field.replace(field.selection(), "123456789");
        assert_eq!(field.text(), "12345");
    }

    #[test]
    fn a_character_of_several_code_points_is_one_step() {
        let mut field = editing("a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}e\u{301}");
        assert!(field.press("backspace", false, false));
        assert_eq!(field.text(), "a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}");
        assert!(field.press("left", false, false));
        assert_eq!(field.selection(), 1..1);
        assert!(field.press("delete", false, false));
        assert_eq!(field.text(), "a");
    }

    #[test]
    fn the_arrows_move_by_characters_and_with_ctrl_by_words() {
        let mut field = editing("né  two three");
        assert!(field.press("home", false, false));
        field.press("right", false, false);
        field.press("right", false, false);
        assert_eq!(field.cursor, 3, "past the two-byte é");
        field.press("right", false, true);
        assert_eq!(&field.text()[..field.cursor], "né  two");
        field.press("end", false, false);
        field.press("left", false, true);
        assert_eq!(&field.text()[field.cursor..], "three");
        field.press("left", false, false);
        field.press("left", false, true);
        assert_eq!(&field.text()[field.cursor..], "two three");
    }

    #[test]
    fn shift_selects_and_an_arrow_without_it_lands_on_the_selection_s_edge() {
        let mut field = editing("abcd");
        field.press("left", true, false);
        field.press("left", true, false);
        assert_eq!(field.selection(), 2..4);
        field.press("left", false, false);
        assert_eq!(field.selection(), 2..2);
        field.press("a", false, true);
        assert_eq!(field.selection(), 0..4);
        field.press("right", false, false);
        assert_eq!(field.selection(), 4..4);
    }

    #[test]
    fn backspace_and_delete_take_a_character_a_word_or_the_selection() {
        let mut field = editing("one two");
        field.press("backspace", false, false);
        assert_eq!(field.text(), "one tw");
        field.press("backspace", false, true);
        assert_eq!(field.text(), "one ");
        field.press("home", false, false);
        field.press("delete", false, false);
        assert_eq!(field.text(), "ne ");
        field.press("delete", false, true);
        assert_eq!(field.text(), " ");
        field.press("a", false, true);
        field.press("backspace", false, false);
        assert_eq!(field.text(), "");
        assert!(field.press("backspace", false, false), "still the field's key when there is nothing left");
        assert!(!field.press("enter", false, false));
        assert!(!field.press("a", false, false), "a letter is typed, not pressed");
    }

    #[test]
    fn an_input_method_counts_in_utf16() {
        let field = editing("e🙂漢");
        assert_eq!(field.utf16_at(field.text().len()), 4);
        assert_eq!(field.range_from_utf16(&(1..3)), 1..5);
        assert_eq!(field.range_from_utf16(&(3..99)), 5..8);
    }

    #[test]
    fn several_lines_keep_breaks_and_tabs_and_no_other_control_character() {
        let mut text = Editing { multiline: true, ..Editing::default() };
        text.replace(0..0, "a\nb\tc\u{7}\r");
        assert_eq!(text.text(), "a\nb\tc");
    }

    #[test]
    fn a_double_click_takes_the_word_under_it() {
        let text = editing("say héllo_1, then");
        assert_eq!(&text.text()[text.word_around(6)], "héllo_1");
        assert_eq!(&text.text()[text.word_around(3)], " ");
        assert_eq!(text.word_around(text.text().len()), text.text().len()..text.text().len());
    }
}
