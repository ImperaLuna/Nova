use nova_notes_api::{NOTE_PIECE_MAX_BYTES, Piece};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub end: usize,
    pub insert: String,
    pub piece: Piece,
}

pub fn changes(before: &str, after: &str) -> Vec<Change> {
    if before == after {
        return Vec::new();
    }
    let (old, new) = (before.as_bytes(), after.as_bytes());
    let mut start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let mut same_end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    while !before.is_char_boundary(old.len() - same_end) || !after.is_char_boundary(new.len() - same_end) {
        same_end -= 1;
    }
    in_pieces(start, old.len() - same_end, &after[start..new.len() - same_end])
}

fn in_pieces(start: usize, end: usize, insert: &str) -> Vec<Change> {
    let mut pieces = Vec::new();
    let (mut at, mut replaced, mut left) = (start, end, insert);
    while left.len() > NOTE_PIECE_MAX_BYTES {
        let mut cut = NOTE_PIECE_MAX_BYTES;
        while !left.is_char_boundary(cut) {
            cut -= 1;
        }
        let piece = if pieces.is_empty() { Piece::First } else { Piece::Middle };
        pieces.push(Change { start: at, end: replaced, insert: left[..cut].to_owned(), piece });
        at += cut;
        replaced = at;
        left = &left[cut..];
    }
    let piece = if pieces.is_empty() { Piece::Whole } else { Piece::Last };
    pieces.push(Change { start: at, end: replaced, insert: left.to_owned(), piece });
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(before: &str, after: &str) -> Vec<Change> {
        let changes = changes(before, after);
        let mut text = before.to_owned();
        for change in &changes {
            assert!(change.insert.len() <= NOTE_PIECE_MAX_BYTES);
            text.replace_range(change.start..change.end, &change.insert);
        }
        assert_eq!(text, after);
        changes
    }

    #[test]
    fn a_change_is_only_what_differs() {
        let found = applied("one two three", "one 2 three");
        assert_eq!((found[0].start, found[0].end, found[0].insert.as_str()), (4, 7, "2"));
        assert_eq!(applied("same", "same"), vec![]);
    }

    #[test]
    fn repeats_and_shared_bytes_of_other_characters_stay_whole() {
        applied("aaa", "aaaa");
        applied("aaaa", "a");
        applied("é", "è");
        applied("日本", "月本");
        applied("🙂", "🙃");
        applied("", "new");
        applied("gone", "");
    }

    #[test]
    fn a_big_paste_goes_in_pieces() {
        let pasted = "漢".repeat(NOTE_PIECE_MAX_BYTES);
        let found = applied("before after", &format!("before {pasted}after"));
        let kinds: Vec<Piece> = found.iter().map(|change| change.piece).collect();
        assert_eq!((kinds.first(), kinds.last()), (Some(&Piece::First), Some(&Piece::Last)));
        assert!(kinds[1..kinds.len() - 1].iter().all(|piece| *piece == Piece::Middle));
    }
}
