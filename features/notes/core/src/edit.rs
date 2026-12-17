use crate::note::Note;
use nova_notes_api::{NOTE_MAX_BYTES, NOTE_PIECE_MAX_BYTES, NoteEdit, Piece};

pub(crate) struct Unfinished {
    pub(crate) id: String,
    revision: u64,
    text: String,
}

pub(crate) enum Edited {
    Unfinished(Unfinished),
    Whole(String),
}

pub(crate) fn apply(note: &Note, unfinished: Option<Unfinished>, edit: &NoteEdit) -> Result<Edited, String> {
    if edit.insert.len() > NOTE_PIECE_MAX_BYTES {
        return Err(format!("an edit inserts at most {NOTE_PIECE_MAX_BYTES} bytes at a time"));
    }
    if edit.revision != note.revision {
        return Err(format!("the note is at revision {}, not {}", note.revision, edit.revision));
    }
    let mut text = match edit.piece {
        Piece::Whole | Piece::First => note.text.clone(),
        Piece::Middle | Piece::Last => {
            unfinished
                .filter(|before| before.id == edit.id && before.revision == edit.revision)
                .ok_or("that change's first piece never came")?
                .text
        }
    };
    let (start, end) = (edit.start as usize, edit.end as usize);
    if start > end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return Err(format!("{start}..{end} isn't a range of the note's text"));
    }
    if text.len() - (end - start) + edit.insert.len() > NOTE_MAX_BYTES {
        return Err(format!("a note holds at most {NOTE_MAX_BYTES} bytes"));
    }
    text.replace_range(start..end, &edit.insert);
    Ok(match edit.piece {
        Piece::First | Piece::Middle => {
            Edited::Unfinished(Unfinished { id: edit.id.clone(), revision: edit.revision, text })
        }
        Piece::Whole | Piece::Last => Edited::Whole(text),
    })
}
