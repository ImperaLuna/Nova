//! The notes feature's messages: plain text notes that novad keeps as
//! they're typed ("soft saved") and writes to `.txt` files when asked
//! ("saved").
//!
//! A client sends a [`Command`]; novad publishes an [`Event`] on [`TOPIC`]
//! with a summary of each note, never the whole texts, right after
//! subscribing and whenever one changes. The work is `nova-notes`
//! (`features/notes/core`).

use nova_carrier::{Published, Topic};
use serde::{Deserialize, Serialize};

/// The topic a client subscribes to for [`Event::Notes`].
pub const TOPIC: Topic = Topic::named("notes");

/// The longest note, in bytes of UTF-8.
pub const NOTE_MAX_BYTES: usize = 2 * 1024 * 1024;

/// The most one [`NoteEdit`] inserts, in bytes. JSON writes a byte as six
/// at most, so a piece stays under the socket's request cap.
pub const NOTE_PIECE_MAX_BYTES: usize = 8 * 1024;

/// The longest title, in characters.
pub const NOTE_TITLE_MAX_CHARS: usize = 200;

/// The longest `search_notes` query, in characters.
pub const NOTE_SEARCH_MAX_CHARS: usize = 200;

/// How many colors a note picks from.
pub const NOTE_COLORS: u8 = 6;

/// The most notes novad keeps, so the event stays under a client's cap.
pub const NOTES_MAX: usize = 5000;

/// Sent by the UI. Arguments with unknown fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Makes an empty note, opens it as the current tab and replies with
    /// its id. When the current note is still empty, that one's id.
    CreateNote,
    /// Opens a note as a tab and makes it the current one.
    OpenNote { id: String },
    /// Closes a note's tab, deleting nothing. Closing the current one
    /// leaves none current, which is the list. A note that's closed with
    /// no title, no text and no file is dropped.
    CloseNote { id: String },
    /// Replies with a [`NoteText`].
    ReadNote { id: String },
    /// Changes a note's text and replies with an [`EditedNote`] once it's
    /// on disk ([`NoteEdit`]).
    EditNote(NoteEdit),
    /// Sets a note's title, which names its file when it's saved.
    TitleNote { id: String, title: String },
    /// Pins a note above the others, or unpins it.
    PinNote { id: String, pinned: bool },
    /// Sets a note's color, under [`NOTE_COLORS`].
    ColorNote { id: String, color: u8 },
    /// Remembers where a note's caret is, in bytes of its text.
    NoteCursor { id: String, at: u32 },
    /// Writes a note to its `.txt` in the notes folder, renamed when its
    /// name changed. Never replaces a file that isn't the note's own, or
    /// that changed since it was saved: the note gets a free name instead.
    SaveNote { id: String },
    /// Hides a note until `undo_delete_note`, or until
    /// `trash_deleted_note` moves it and its file to the trash. Deleting
    /// another one trashes the one that was hidden.
    DeleteNote { id: String },
    /// Brings the hidden note back, with its tab.
    UndoDeleteNote,
    /// Moves the hidden note and its file to the trash.
    TrashDeletedNote,
    /// Replies with the ids of the notes whose title or text holds `query`,
    /// whatever its case, in the event's order.
    SearchNotes { query: String },
}

/// One change to a note's text: `start..end`, in bytes of the text at
/// `revision`, becomes `insert`. novad refuses it when the note is at
/// another revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteEdit {
    pub id: String,
    pub revision: u64,
    pub start: u32,
    pub end: u32,
    /// At most [`NOTE_PIECE_MAX_BYTES`].
    pub insert: String,
    /// Which piece of a change too big for one request this is.
    #[serde(default, skip_serializing_if = "Piece::is_whole")]
    pub piece: Piece,
    /// The text was typed over an older one than the note's file holds, so
    /// saving writes a new file beside it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
}

/// A piece of a [`NoteEdit`]. Every piece names the revision the change
/// began at, and `start` and `end` count in the text with the pieces before
/// it applied. The note changes with the last one, all at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Piece {
    /// The whole change.
    #[default]
    Whole,
    /// The first piece, which forgets any unfinished change.
    First,
    Middle,
    Last,
}

impl Piece {
    /// Whether it's the whole change.
    pub fn is_whole(&self) -> bool {
        *self == Self::Whole
    }
}

/// What `edit_note` replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditedNote {
    /// The note's revision now.
    pub revision: u64,
}

/// What `read_note` replies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteText {
    pub text: String,
    pub revision: u64,
    /// As in [`NoteSummary::saved`].
    pub saved: bool,
    /// Where the caret was, in bytes.
    pub cursor: u32,
}

/// Pushed by novad on [`TOPIC`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Event {
    /// The notes, sent right after subscribing and whenever any of it
    /// changes.
    Notes(Notes),
}

impl Published for Event {
    fn topic(&self) -> Option<Topic> {
        Some(TOPIC)
    }
}

/// What the notes drawer shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notes {
    /// The pinned ones first, then the last changed first. The hidden one
    /// ([`Notes::deleted`]) isn't among them.
    pub notes: Vec<NoteSummary>,
    /// The open tabs' ids, in their order.
    pub open: Vec<String>,
    /// The note in view. None is the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The note that Undo brings back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<DeletedNote>,
    /// What novad couldn't write, in words to show as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A note, without its text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteSummary {
    pub id: String,
    /// Its title as typed.
    pub title: String,
    /// What to call it: the title, else its first line, else "".
    pub name: String,
    /// The first lines under the name, a few short ones.
    pub excerpt: Vec<String>,
    pub pinned: bool,
    pub color: u8,
    /// When it last changed, in Unix seconds.
    pub changed: i64,
    /// Goes up with each change to the text.
    pub revision: u64,
    /// Its file holds its text and has its name. Otherwise it's soft saved.
    pub saved: bool,
    /// Its file's name in the notes folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// The note that Undo brings back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeletedNote {
    pub id: String,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_event_is_on_its_topic() {
        assert_eq!(Event::Notes(Notes::default()).topic(), Some(TOPIC));
    }

    #[test]
    fn the_biggest_piece_fits_in_a_request_however_json_escapes_it() {
        let insert = "\u{1}".repeat(NOTE_PIECE_MAX_BYTES);
        let edit = NoteEdit {
            id: "f".repeat(16),
            revision: u64::MAX,
            start: u32::MAX,
            end: u32::MAX,
            insert,
            piece: Piece::Middle,
            apart: true,
        };
        let request = nova_carrier::Request { id: Some(u64::MAX), command: Command::EditNote(edit) };
        let line = nova_carrier::encode(request).unwrap();
        assert!(line.len() as u64 <= nova_carrier::envelope::REQUEST_MAX_BYTES, "{}", line.len());
    }

    #[test]
    fn unknown_fields_are_refused() {
        let extra = serde_json::json!({
            "cmd": "edit_note",
            "args": {"id": "1", "revision": 0, "start": 0, "end": 0, "insert": "", "extra": 1}
        });
        assert!(serde_json::from_value::<Command>(extra).is_err());
    }
}
