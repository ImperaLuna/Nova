use std::borrow::Cow;
use std::ops::Range;

const PIECE_MAX_BYTES: usize = 4096;
const TAB_SHOWN: &str = "    ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paragraphs(Vec<Range<usize>>);

impl Paragraphs {
    pub fn of(text: &str) -> Self {
        let mut found = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            let end = start + line.len();
            let mut from = start;
            while end - from > PIECE_MAX_BYTES {
                let cut = from + piece_end(&text[from..end]);
                found.push(from..cut);
                from = cut;
            }
            found.push(from..end);
            start = end + 1;
        }
        Self(found)
    }

    pub fn last(&self) -> usize {
        self.0.len() - 1
    }

    pub fn range(&self, paragraph: usize) -> Range<usize> {
        self.0[paragraph.min(self.last())].clone()
    }

    pub fn holding(&self, index: usize) -> usize {
        self.0.partition_point(|range| range.start <= index).saturating_sub(1)
    }

    pub fn breaks_line(&self, paragraph: usize) -> bool {
        self.0.get(paragraph + 1).is_some_and(|next| next.start > self.0[paragraph].end)
    }

    pub fn continues(&self, paragraph: usize) -> bool {
        paragraph < self.last() && !self.breaks_line(paragraph)
    }
}

fn piece_end(line: &str) -> usize {
    let mut most = PIECE_MAX_BYTES;
    while !line.is_char_boundary(most) {
        most -= 1;
    }
    match line[..most].rfind(' ') {
        Some(space) if space > 0 => space + 1,
        _ => most,
    }
}

pub(crate) fn shown(paragraph: &str) -> Cow<'_, str> {
    if paragraph.contains('\t') { paragraph.replace('\t', TAB_SHOWN).into() } else { paragraph.into() }
}

pub(crate) fn shown_at(paragraph: &str, index: usize) -> usize {
    let tabs = paragraph.as_bytes()[..index].iter().filter(|byte| **byte == b'\t').count();
    index + tabs * (TAB_SHOWN.len() - 1)
}

pub(crate) fn index_at(paragraph: &str, shown: usize) -> usize {
    let mut passed = 0;
    for (index, character) in paragraph.char_indices() {
        let width = if character == '\t' { TAB_SHOWN.len() } else { character.len_utf8() };
        if shown < passed + width {
            let nearer_the_end = character == '\t' && (shown - passed) * 2 >= width;
            return if nearer_the_end { index + 1 } else { index };
        }
        passed += width;
    }
    paragraph.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_is_a_paragraph_the_empty_ones_too() {
        assert_eq!(Paragraphs::of("").0, vec![0..0]);
        assert_eq!(Paragraphs::of("ab\n\ncd\n").0, vec![0..2, 3..3, 4..6, 7..7]);
    }

    #[test]
    fn an_index_is_in_the_paragraph_it_starts_or_ends() {
        let found = Paragraphs::of("ab\n\ncd");
        let held: Vec<usize> = (0..=6).map(|index| found.holding(index)).collect();
        assert_eq!(held, [0, 0, 0, 1, 2, 2, 2]);
    }

    #[test]
    fn a_very_long_line_is_cut_after_a_space_and_loses_nothing() {
        let text = "word ".repeat(2000);
        let found = Paragraphs::of(&text);
        assert!(found.0.len() > 1);
        assert!(found.continues(0) && !found.breaks_line(0));
        assert!(found.0.iter().all(|range| range.len() <= PIECE_MAX_BYTES));
        let joined: String = found.0.iter().map(|range| &text[range.clone()]).collect();
        assert_eq!(joined, text);
        assert!(text[found.range(0)].ends_with(' '));
    }

    #[test]
    fn a_long_line_without_spaces_is_cut_between_characters() {
        let text = "漢".repeat(3000);
        let found = Paragraphs::of(&text);
        assert!(found.0.iter().all(|range| text.is_char_boundary(range.start) && range.len() <= PIECE_MAX_BYTES));
        assert_eq!(found.range(found.last()).end, text.len());
    }

    #[test]
    fn a_tab_shows_as_spaces_and_maps_back() {
        let text = "a\tb";
        assert_eq!(shown(text), "a    b");
        assert_eq!([0, 1, 2, 3].map(|index| shown_at(text, index)), [0, 1, 5, 6]);
        assert_eq!([0, 1, 2, 3, 5, 6].map(|shown| index_at(text, shown)), [0, 1, 1, 2, 2, 3]);
    }
}
