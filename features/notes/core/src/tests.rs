use super::*;
use nova_carrier::log::LogLevel;
use nova_hub::{ClientQueue, Outgoing};
use nova_notes_api::Piece;
use nova_test_support::{TempDir, wait_until};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::Receiver;
use std::time::Duration;

const FOLLOWS_WITHIN: Duration = Duration::from_secs(10);

struct Fixture {
    dir: TempDir,
    notes: Arc<Notes>,
    hub: Arc<Hub>,
    sent: Receiver<Outgoing>,
    _client: UnixStream,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.notes.stop();
    }
}

fn sources(dir: &Path) -> Sources {
    Sources::new(&dir.join("state"), &dir.join("share"), Some(dir.to_owned()))
}

fn start(dir: &Path, hub: &Arc<Hub>, sources: Sources) -> Arc<Notes> {
    let logger = Arc::new(Logger::open(&dir.join("logs"), LogLevel::Debug, false, Arc::clone(hub)).unwrap());
    Notes::start(sources, Ok(dir.join("Documents/Notes")), Arc::clone(hub), logger)
}

impl Fixture {
    fn new(name: &str) -> Self {
        Self::in_dir(TempDir::new(&format!("notes-{name}")))
    }

    fn in_dir(dir: TempDir) -> Self {
        let hub = Arc::new(Hub::default());
        let (client, ours) = UnixStream::pair().unwrap();
        let (queue, sent) = ClientQueue::new(&ours).unwrap();
        hub.subscribe(hub.register(queue), nova_notes_api::TOPIC);
        Self { notes: start(&dir, &hub, sources(&dir)), dir, hub, sent, _client: client }
    }

    fn restart(&mut self) {
        self.restart_with(sources(&self.dir));
    }

    fn restart_with(&mut self, sources: Sources) {
        self.notes.stop();
        self.notes = start(&self.dir, &self.hub, sources);
    }

    fn lock_store(&self, locked: bool) {
        let mode = if locked { 0o500 } else { 0o700 };
        std::fs::set_permissions(&self.notes.store.folder, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn names_in(&self, folder: &str) -> Vec<String> {
        let entries = std::fs::read_dir(self.dir.join(folder)).unwrap();
        let mut names: Vec<String> = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    fn shown(&self) -> nova_notes_api::Notes {
        snapshot(&lock(&self.notes.state))
    }

    fn note(&self, id: &str) -> NoteSummary {
        self.shown().notes.into_iter().find(|note| note.id == id).unwrap()
    }

    fn text(&self, id: &str) -> String {
        self.notes.read(id).unwrap().text
    }

    fn write(&self, id: &str, text: &str) {
        let now = self.notes.read(id).unwrap();
        self.notes.edit(&edit(id, now.revision, 0..now.text.len(), text)).unwrap();
    }

    fn written(&self, title: &str, text: &str) -> String {
        let id = self.notes.create().unwrap();
        self.notes.title(&id, title).unwrap();
        self.write(&id, text);
        id
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join("Documents/Notes").join(name)
    }

    fn file_text(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap()
    }

    fn put_file(&self, name: &str, text: &str) {
        std::fs::create_dir_all(self.dir.join("Documents/Notes")).unwrap();
        std::fs::write(self.file(name), text).unwrap();
    }

    fn soft_file(&self, id: &str) -> PathBuf {
        self.notes.store.path(id)
    }
}

fn edit(id: &str, revision: u64, range: std::ops::Range<usize>, insert: &str) -> NoteEdit {
    NoteEdit {
        id: id.into(),
        revision,
        start: range.start as u32,
        end: range.end as u32,
        insert: insert.into(),
        piece: Piece::Whole,
        apart: false,
    }
}

#[test]
fn a_new_user_has_no_notes_and_no_folders_are_made_for_them() {
    let fixture = Fixture::new("new-user");
    assert_eq!(fixture.shown(), nova_notes_api::Notes::default());
    assert!(!fixture.dir.join("share").exists() && !fixture.dir.join("Documents").exists());
}

#[test]
fn an_acknowledged_edit_is_on_disk_privately() {
    let fixture = Fixture::new("durable");
    let id = fixture.written("", "kept as it's typed");
    let path = fixture.soft_file(&id);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["text"], "kept as it's typed");
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn text_tabs_and_caret_come_back_after_a_restart() {
    let mut fixture = Fixture::new("restart");
    let first = fixture.written("First", "one\ntwo");
    let second = fixture.written("", "second");
    fixture.notes.open(&first).unwrap();
    fixture.notes.cursor(&first, 4).unwrap();
    fixture.restart();
    let shown = fixture.shown();
    assert_eq!((shown.open, shown.current), (vec![first.clone(), second], Some(first.clone())));
    assert_eq!(fixture.notes.read(&first).unwrap().cursor, 4);
    assert_eq!(fixture.text(&first), "one\ntwo");
}

#[test]
fn losing_the_session_loses_no_note() {
    let mut fixture = Fixture::new("no-session");
    let id = fixture.written("Kept", "text");
    std::fs::remove_dir_all(fixture.dir.join("state")).unwrap();
    fixture.restart();
    assert_eq!(fixture.shown().open, Vec::<String>::new());
    assert_eq!(fixture.text(&id), "text");
}

#[test]
fn the_scrapped_nova_s_notes_json_is_never_touched() {
    let dir = TempDir::new("notes-old-file");
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/notes.json"), "{\"open\":[\"old\"]}").unwrap();
    let mut fixture = Fixture::in_dir(dir);
    fixture.written("New", "text");
    fixture.restart();
    assert_eq!(std::fs::read_to_string(fixture.dir.join("state/notes.json")).unwrap(), "{\"open\":[\"old\"]}");
}

#[test]
fn a_damaged_note_is_set_aside_never_emptied() {
    let mut fixture = Fixture::new("damaged");
    let id = fixture.written("", "precious");
    let path = fixture.soft_file(&id);
    std::fs::write(&path, "{\"text\":\"half a fi").unwrap();
    fixture.restart();
    assert_eq!(fixture.shown().notes, vec![]);
    assert!(!path.exists());
    let aside = std::fs::read_dir(path.parent().unwrap()).unwrap().next().unwrap().unwrap().path();
    assert!(aside.display().to_string().contains(".json.unreadable-"));
    assert_eq!(std::fs::read_to_string(aside).unwrap(), "{\"text\":\"half a fi");
}

#[test]
fn a_big_change_lands_with_its_last_piece() {
    let fixture = Fixture::new("pieces");
    let id = fixture.written("", "ab");
    let revision = fixture.notes.read(&id).unwrap().revision;
    let piece = |at: usize, insert: &str, piece| NoteEdit { piece, ..edit(&id, revision, at..at, insert) };
    fixture.notes.edit(&piece(1, "11", Piece::First)).unwrap();
    fixture.notes.edit(&piece(3, "22", Piece::Middle)).unwrap();
    assert_eq!(fixture.text(&id), "ab", "nothing changes before the last piece");
    let edited = fixture.notes.edit(&piece(5, "33", Piece::Last)).unwrap();
    assert_eq!((edited.revision, fixture.text(&id)), (revision + 1, "a112233b".into()));
}

#[test]
fn another_note_s_edit_between_pieces_keeps_the_big_change() {
    let fixture = Fixture::new("pieces-between");
    let id = fixture.written("", "ab");
    let other = fixture.written("", "other");
    let revision = fixture.notes.read(&id).unwrap().revision;
    let piece = |at: usize, insert: &str, piece| NoteEdit { piece, ..edit(&id, revision, at..at, insert) };
    fixture.notes.edit(&piece(1, "11", Piece::First)).unwrap();
    fixture.write(&other, "typed meanwhile");
    fixture.notes.edit(&piece(3, "22", Piece::Last)).unwrap();
    assert_eq!(fixture.text(&id), "a1122b");
}

#[test]
fn bad_edits_are_refused_and_change_nothing() {
    let fixture = Fixture::new("bad-edits");
    let id = fixture.written("", "héllo");
    let at = fixture.notes.read(&id).unwrap().revision;
    let refused = |edit: NoteEdit| assert!(fixture.notes.edit(&edit).is_err(), "{edit:?}");
    refused(edit(&id, at + 1, 0..0, "stale"));
    refused(edit(&id, at, 2..2, "inside é"));
    refused(edit(&id, at, 0..99, "past the end"));
    refused(edit(&id, at, 0..0, &"x".repeat(nova_notes_api::NOTE_PIECE_MAX_BYTES + 1)));
    refused(NoteEdit { piece: Piece::Last, ..edit(&id, at, 0..0, "no first piece") });
    refused(edit("../../passwd", at, 0..0, "x"));
    assert_eq!(fixture.text(&id), "héllo");
}

#[test]
fn a_note_stops_at_its_size_cap() {
    let fixture = Fixture::new("cap");
    let id = fixture.notes.create().unwrap();
    let chunk = "x".repeat(nova_notes_api::NOTE_PIECE_MAX_BYTES);
    let count = nova_notes_api::NOTE_MAX_BYTES / chunk.len();
    for index in 0..count {
        let at = index * chunk.len();
        let piece = match index {
            0 => Piece::First,
            _ if index + 1 == count => Piece::Last,
            _ => Piece::Middle,
        };
        fixture.notes.edit(&NoteEdit { piece, ..edit(&id, 0, at..at, &chunk) }).unwrap();
    }
    assert_eq!(fixture.text(&id).len(), nova_notes_api::NOTE_MAX_BYTES);
    assert!(fixture.notes.edit(&edit(&id, 1, 0..0, "x")).is_err());
}

#[test]
fn a_failed_soft_save_is_said_and_keeps_the_last_text() {
    let fixture = Fixture::new("soft-fails");
    let id = fixture.written("", "safe");
    let folder = fixture.soft_file(&id).parent().unwrap().to_owned();
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    let now = fixture.notes.read(&id).unwrap();
    let refused = fixture.notes.edit(&edit(&id, now.revision, 0..0, "un")).unwrap_err();
    assert_eq!(refused, "Cannot write to ~/share/nova/notes");
    assert_eq!(fixture.shown().problem, Some(refused));
    assert_eq!(fixture.text(&id), "safe");
}

#[test]
fn closing_keeps_a_note_and_drops_only_an_empty_one() {
    let fixture = Fixture::new("close");
    let written = fixture.written("", "words");
    let empty = fixture.notes.create().unwrap();
    fixture.notes.close(&empty).unwrap();
    fixture.notes.close(&written).unwrap();
    let shown = fixture.shown();
    assert_eq!((shown.open, shown.current), (vec![], None));
    assert_eq!(shown.notes.iter().map(|note| note.id.as_str()).collect::<Vec<_>>(), [written.as_str()]);
    assert!(!fixture.soft_file(&empty).exists());
}

#[test]
fn a_second_new_note_reuses_the_empty_one() {
    let fixture = Fixture::new("create-twice");
    assert_eq!(fixture.notes.create().unwrap(), fixture.notes.create().unwrap());
}

#[test]
fn closing_another_tab_keeps_the_current_one() {
    let fixture = Fixture::new("close-other");
    let first = fixture.written("", "first");
    let second = fixture.written("", "second");
    fixture.notes.close(&first).unwrap();
    assert_eq!(fixture.shown().current, Some(second));
}

#[test]
fn save_writes_a_txt_named_by_the_title() {
    let fixture = Fixture::new("save");
    let id = fixture.written("Node.js", "one\ntwo");
    assert!(!fixture.note(&id).saved);
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.file_text("Node.js.txt"), "one\ntwo");
    let mode = std::fs::metadata(fixture.file("Node.js.txt")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(fixture.note(&id).saved);
    assert_eq!(fixture.note(&id).file.as_deref(), Some("Node.js.txt"));
    fixture.write(&id, "three");
    assert!(!fixture.note(&id).saved, "an edit makes it soft saved");
    assert_eq!(fixture.file_text("Node.js.txt"), "one\ntwo", "only Save writes the file");
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.file_text("Node.js.txt"), "three");
}

#[test]
fn an_untitled_note_is_named_by_its_first_line() {
    let fixture = Fixture::new("save-untitled");
    let id = fixture.written("", "Buy limes\nand rice");
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.file_text("Buy limes.txt"), "Buy limes\nand rice");
}

#[test]
fn save_never_replaces_another_file() {
    let fixture = Fixture::new("save-taken");
    fixture.put_file("Today.txt", "someone else's");
    let id = fixture.written("Today", "mine");
    fixture.notes.save(&id).unwrap();
    assert_eq!(
        (fixture.file_text("Today.txt"), fixture.file_text("Today 2.txt")),
        ("someone else's".into(), "mine".into())
    );
    fixture.write(&id, "mine again");
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.file_text("Today 2.txt"), "mine again", "its own file is replaced");
    assert!(!fixture.file("Today 3.txt").exists());
}

#[test]
fn a_new_title_renames_the_file_on_save() {
    let fixture = Fixture::new("rename");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.title(&id, "Monday").unwrap();
    assert!(!fixture.note(&id).saved);
    assert!(fixture.file("Today.txt").exists(), "only Save renames");
    fixture.notes.save(&id).unwrap();
    assert!(!fixture.file("Today.txt").exists());
    assert_eq!(fixture.file_text("Monday.txt"), "text");
}

#[test]
fn a_rename_onto_a_taken_name_gets_a_number() {
    let fixture = Fixture::new("rename-taken");
    fixture.put_file("Monday.txt", "theirs");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.title(&id, "Monday").unwrap();
    fixture.notes.save(&id).unwrap();
    assert_eq!((fixture.file_text("Monday.txt"), fixture.file_text("Monday 2.txt")), ("theirs".into(), "text".into()));
    assert!(!fixture.file("Today.txt").exists());
}

#[test]
fn a_title_can_t_leave_the_folder() {
    let fixture = Fixture::new("escape");
    let id = fixture.written("../../escaped", "text");
    fixture.notes.save(&id).unwrap();
    assert!(!fixture.dir.join("escaped.txt").exists());
    assert_eq!(fixture.file_text("-..-escaped.txt"), "text");
}

#[test]
fn saving_leaves_the_old_drafts_folder_alone() {
    let fixture = Fixture::new("drafts");
    std::fs::create_dir_all(fixture.file(".drafts")).unwrap();
    fixture.put_file(".drafts/old.txt", "from the scrapped Nova");
    let id = fixture.written(".drafts", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.rescan();
    assert_eq!(fixture.file_text(".drafts/old.txt"), "from the scrapped Nova");
    assert_eq!(fixture.shown().notes.len(), 1, "other files are no notes");
}

#[test]
fn a_failed_save_says_only_where_it_cannot_write() {
    let fixture = Fixture::new("save-fails");
    std::fs::write(fixture.dir.join("Documents"), "a file").unwrap();
    let id = fixture.written("Today", "text");
    assert_eq!(fixture.notes.save(&id).unwrap_err(), "Cannot write to ~/Documents/Notes");
    assert_eq!(fixture.shown().problem.as_deref(), Some("Cannot write to ~/Documents/Notes"));
    assert_eq!(fixture.text(&id), "text");
    std::fs::remove_file(fixture.dir.join("Documents")).unwrap();
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.shown().problem, None);
}

#[test]
fn a_saved_note_follows_an_edit_from_another_app() {
    let fixture = Fixture::new("follow");
    let id = fixture.written("Today", "mine");
    fixture.notes.save(&id).unwrap();
    fixture.put_file("Today.txt", "from VS Code\r\nline two");
    wait_until(FOLLOWS_WITHIN, "the note to take the file's text", || fixture.text(&id) == "from VS Code\nline two");
    assert!(fixture.note(&id).saved);
}

#[test]
fn a_saved_note_follows_a_file_replaced_by_a_rename() {
    let fixture = Fixture::new("follow-replace");
    let id = fixture.written("Today", "mine");
    fixture.notes.save(&id).unwrap();
    fixture.put_file("editor-temp", "replaced");
    std::fs::rename(fixture.file("editor-temp"), fixture.file("Today.txt")).unwrap();
    wait_until(FOLLOWS_WITHIN, "the note to take the new file's text", || fixture.text(&id) == "replaced");
}

#[test]
fn what_changed_while_novad_was_away_is_followed_at_start() {
    let mut fixture = Fixture::new("follow-start");
    let id = fixture.written("Today", "mine");
    fixture.notes.save(&id).unwrap();
    fixture.notes.stop();
    fixture.put_file("Today.txt", "changed meanwhile");
    fixture.restart();
    assert_eq!(fixture.text(&id), "changed meanwhile");
}

#[test]
fn when_both_changed_save_writes_a_second_file() {
    let fixture = Fixture::new("conflict");
    let id = fixture.written("Today", "first");
    fixture.notes.save(&id).unwrap();
    fixture.write(&id, "mine");
    fixture.put_file("Today.txt", "theirs");
    fixture.notes.rescan();
    assert_eq!(fixture.text(&id), "mine");
    fixture.notes.save(&id).unwrap();
    assert_eq!((fixture.file_text("Today.txt"), fixture.file_text("Today 2.txt")), ("theirs".into(), "mine".into()));
}

#[test]
fn typing_over_a_followed_edit_saves_beside_it() {
    let fixture = Fixture::new("apart");
    let id = fixture.written("Today", "first");
    fixture.notes.save(&id).unwrap();
    fixture.put_file("Today.txt", "theirs");
    fixture.notes.rescan();
    let now = fixture.notes.read(&id).unwrap();
    let typed = NoteEdit { apart: true, ..edit(&id, now.revision, 0..now.text.len(), "mine") };
    fixture.notes.edit(&typed).unwrap();
    fixture.notes.save(&id).unwrap();
    assert_eq!((fixture.file_text("Today.txt"), fixture.file_text("Today 2.txt")), ("theirs".into(), "mine".into()));
}

#[test]
fn a_renamed_title_never_removes_a_file_that_changed() {
    let fixture = Fixture::new("rename-changed");
    let id = fixture.written("Today", "first");
    fixture.notes.save(&id).unwrap();
    fixture.notes.title(&id, "Monday").unwrap();
    fixture.put_file("Today.txt", "theirs");
    fixture.notes.save(&id).unwrap();
    assert_eq!((fixture.file_text("Today.txt"), fixture.file_text("Monday.txt")), ("theirs".into(), "first".into()));
}

#[test]
fn a_file_deleted_elsewhere_leaves_the_note_soft_saved() {
    let fixture = Fixture::new("file-gone");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    std::fs::remove_file(fixture.file("Today.txt")).unwrap();
    fixture.notes.rescan();
    let note = fixture.note(&id);
    assert_eq!((note.saved, note.file), (false, None));
    assert_eq!(fixture.text(&id), "text");
}

#[test]
fn a_name_freed_elsewhere_and_saved_again_belongs_to_one_note() {
    let fixture = Fixture::new("name-reused");
    let first = fixture.written("Todo", "first");
    fixture.notes.save(&first).unwrap();
    std::fs::remove_file(fixture.file("Todo.txt")).unwrap();
    let second = fixture.written("Todo", "second");
    fixture.notes.save(&second).unwrap();
    fixture.notes.rescan();
    assert_eq!((fixture.text(&first), fixture.note(&first).file), ("first".into(), None));
    assert_eq!(fixture.note(&second).file.as_deref(), Some("Todo.txt"));
    fixture.notes.delete(&first).unwrap();
    fixture.notes.trash_deleted().unwrap();
    assert_eq!(fixture.file_text("Todo.txt"), "second");
}

#[test]
fn a_file_that_is_no_text_is_never_loaded_or_replaced() {
    let fixture = Fixture::new("foreign");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    std::fs::write(fixture.file("Today.txt"), b"\xff\xfe binary").unwrap();
    fixture.notes.rescan();
    assert_eq!((fixture.text(&id), fixture.note(&id).saved), ("text".into(), false));
    fixture.notes.save(&id).unwrap();
    assert_eq!(std::fs::read(fixture.file("Today.txt")).unwrap(), b"\xff\xfe binary");
    assert_eq!(fixture.file_text("Today 2.txt"), "text");
}

#[test]
fn a_link_in_the_note_s_place_is_never_followed() {
    let fixture = Fixture::new("link");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    let secret = fixture.dir.join("secret");
    std::fs::write(&secret, "secret").unwrap();
    std::fs::remove_file(fixture.file("Today.txt")).unwrap();
    std::os::unix::fs::symlink(&secret, fixture.file("Today.txt")).unwrap();
    fixture.notes.rescan();
    fixture.notes.save(&id).unwrap();
    assert_eq!((fixture.text(&id), std::fs::read_to_string(&secret).unwrap()), ("text".into(), "secret".into()));
}

#[test]
fn undo_brings_back_tab_text_and_caret() {
    let fixture = Fixture::new("undo");
    let first = fixture.written("", "first");
    let second = fixture.written("", "second");
    let third = fixture.written("", "third");
    fixture.notes.open(&second).unwrap();
    fixture.notes.cursor(&second, 3).unwrap();
    fixture.notes.delete(&second).unwrap();
    let hidden = fixture.shown();
    assert_eq!((hidden.notes.len(), hidden.current), (2, None));
    assert_eq!(hidden.deleted.map(|deleted| deleted.name), Some("second".into()));
    fixture.notes.undo_delete().unwrap();
    let back = fixture.shown();
    assert_eq!((back.open, back.current), (vec![first, second.clone(), third], Some(second.clone())));
    assert_eq!(fixture.notes.read(&second).unwrap().cursor, 3);
}

#[test]
fn deleting_moves_both_copies_to_the_trash() {
    let fixture = Fixture::new("trash");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.delete(&id).unwrap();
    assert!(fixture.file("Today.txt").exists(), "nothing moves while Undo shows");
    fixture.notes.trash_deleted().unwrap();
    let trashed = fixture.dir.join("share/Trash/files");
    assert_eq!(std::fs::read_to_string(trashed.join("Today.txt")).unwrap(), "text");
    assert!(trashed.join(format!("{id}.json")).exists());
    assert!(!fixture.file("Today.txt").exists() && !fixture.soft_file(&id).exists());
    assert_eq!(fixture.shown(), nova_notes_api::Notes::default());
}

#[test]
fn a_soft_copy_restored_from_the_trash_is_a_note_again() {
    let fixture = Fixture::new("restore");
    let id = fixture.written("", "back again");
    fixture.notes.delete(&id).unwrap();
    fixture.notes.trash_deleted().unwrap();
    std::fs::rename(fixture.dir.join(format!("share/Trash/files/{id}.json")), fixture.soft_file(&id)).unwrap();
    wait_until(FOLLOWS_WITHIN, "the restored note", || fixture.shown().notes.len() == 1);
    assert_eq!(fixture.text(&id), "back again");
}

#[test]
fn deleting_another_note_trashes_the_one_before() {
    let fixture = Fixture::new("delete-twice");
    let first = fixture.written("", "first");
    let second = fixture.written("", "second");
    fixture.notes.delete(&first).unwrap();
    fixture.notes.delete(&second).unwrap();
    assert!(!fixture.soft_file(&first).exists() && fixture.soft_file(&second).exists());
}

#[test]
fn a_restart_before_the_trash_leaves_the_note_in_place() {
    let mut fixture = Fixture::new("delete-crash");
    let id = fixture.written("", "still here");
    fixture.notes.delete(&id).unwrap();
    fixture.restart();
    assert_eq!(fixture.text(&id), "still here");
    assert_eq!(fixture.shown().notes.len(), 1);
}

#[test]
fn a_failed_move_to_the_trash_loses_nothing() {
    let fixture = Fixture::new("trash-fails");
    let id = fixture.written("", "text");
    std::fs::write(fixture.dir.join("share/Trash"), "a file").unwrap();
    fixture.notes.delete(&id).unwrap();
    assert_eq!(fixture.notes.trash_deleted().unwrap_err(), "Cannot write to ~/share/Trash");
    assert_eq!(fixture.shown().notes.len(), 1);
    assert_eq!(fixture.text(&id), "text");
}

#[test]
fn search_reads_titles_and_text_whatever_their_case() {
    let fixture = Fixture::new("search");
    let titled = fixture.written("NixOS", "flake");
    let body = fixture.written("Commands", "nix develop");
    fixture.written("Groceries", "limes");
    let mut found = fixture.notes.search("NIX").unwrap();
    found.sort();
    let mut wanted = vec![titled, body];
    wanted.sort();
    assert_eq!(found, wanted);
}

#[test]
fn pinned_notes_come_first() {
    let fixture = Fixture::new("pin");
    let older = fixture.written("", "older");
    fixture.written("", "newer");
    fixture.notes.pin(&older, true).unwrap();
    assert_eq!(fixture.shown().notes[0].id, older);
    assert!(fixture.notes.color(&older, NOTE_COLORS).is_err());
}

#[test]
fn the_event_carries_summaries_and_never_the_texts() {
    let fixture = Fixture::new("event");
    let id = fixture.written("Title", &format!("line\n{}", "x".repeat(5000)));
    let events: Vec<String> = fixture
        .sent
        .try_iter()
        .filter_map(|sent| match sent {
            Outgoing::Line(line) => Some(line),
            Outgoing::Flushed(_) => None,
        })
        .collect();
    let last = events.last().unwrap();
    assert!(last.contains(&id) && last.len() < 1000, "{last}");
}

#[test]
fn a_stopped_notes_writes_nothing() {
    let fixture = Fixture::new("stopped");
    fixture.notes.stop();
    assert!(fixture.notes.create().is_err());
    assert!(!fixture.dir.join("share").exists());
}

#[test]
fn an_untitled_note_keeps_following_when_its_first_line_changes() {
    let fixture = Fixture::new("follow-untitled");
    let id = fixture.written("", "first");
    fixture.notes.save(&id).unwrap();
    for text in ["second", "third"] {
        fixture.put_file("first.txt", text);
        fixture.notes.rescan();
        assert_eq!((fixture.text(&id), fixture.note(&id).saved), (text.to_string(), true));
    }
}

#[test]
fn deleting_leaves_a_file_that_stopped_being_the_note_s() {
    let fixture = Fixture::new("trash-apart");
    let id = fixture.written("Today", "mine");
    fixture.notes.save(&id).unwrap();
    std::fs::write(fixture.file("Today.txt"), b"\xff\xfe theirs").unwrap();
    fixture.notes.rescan();
    fixture.notes.delete(&id).unwrap();
    fixture.notes.trash_deleted().unwrap();
    assert_eq!(std::fs::read(fixture.file("Today.txt")).unwrap(), b"\xff\xfe theirs");
    assert!(!fixture.soft_file(&id).exists());
}

#[test]
fn a_soft_save_never_opens_the_saved_files() {
    let mut fixture = Fixture::new("light-rescan");
    for title in ["One", "Two"] {
        let id = fixture.written(title, "text");
        fixture.notes.save(&id).unwrap();
    }
    let typed = fixture.written("Typed", "text");
    let restored = fixture.written("Restored", "text");
    fixture.notes.stop();
    let aside = fixture.dir.join("aside.json");
    std::fs::rename(fixture.soft_file(&restored), &aside).unwrap();
    fixture.restart();
    let opened = nova_inotify::Inotify::new(libc::IN_OPEN).unwrap();
    opened.watch(&fixture.dir.join("Documents/Notes")).unwrap();
    fixture.write(&typed, "typed");
    std::fs::rename(&aside, fixture.soft_file(&restored)).unwrap();
    wait_until(FOLLOWS_WITHIN, "the store's rescan", || fixture.shown().notes.len() == 4);
    let seen = opened.read_until(Some(std::time::Instant::now())).unwrap().unwrap();
    assert_eq!(seen.found.into_iter().map(|change| change.path).collect::<Vec<_>>(), Vec::<PathBuf>::new());
}

#[test]
fn an_edit_from_another_app_shows_once_typing_is_undone() {
    let mut fixture = Fixture::new("follow-undone");
    let id = fixture.written("Today", "first");
    fixture.notes.save(&id).unwrap();
    fixture.write(&id, "typed");
    fixture.notes.stop();
    fixture.put_file("Today.txt", "theirs");
    fixture.restart();
    assert_eq!(fixture.text(&id), "typed");
    fixture.write(&id, "first");
    wait_until(FOLLOWS_WITHIN, "the note to take the file's text", || fixture.text(&id) == "theirs");
}

#[test]
fn a_rename_that_can_t_remove_the_old_file_still_owns_the_new_one() {
    let mut fixture = Fixture::new("rename-stuck");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    let refuse = |_: &Path| Err(std::io::ErrorKind::PermissionDenied.into());
    fixture.restart_with(Sources { remove: refuse, ..sources(&fixture.dir) });
    fixture.notes.title(&id, "Monday").unwrap();
    assert_eq!(fixture.notes.save(&id).unwrap_err(), "Cannot remove ~/Documents/Notes/Today.txt");
    assert_eq!(fixture.note(&id).file.as_deref(), Some("Monday.txt"));
    fixture.write(&id, "more");
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.shown().problem, None);
    assert_eq!(fixture.names_in("Documents/Notes"), ["Monday.txt", "Today.txt"]);
    assert_eq!((fixture.file_text("Monday.txt"), fixture.file_text("Today.txt")), ("more".into(), "text".into()));
}

#[test]
fn a_rename_the_store_can_t_record_makes_no_second_file() {
    let fixture = Fixture::new("rename-unrecorded");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.title(&id, "Monday").unwrap();
    fixture.lock_store(true);
    assert_eq!(fixture.notes.save(&id).unwrap_err(), "Cannot write to ~/share/nova/notes");
    fixture.lock_store(false);
    fixture.notes.save(&id).unwrap();
    assert_eq!(fixture.names_in("Documents/Notes"), ["Monday.txt"]);
    assert_eq!((fixture.file_text("Monday.txt"), fixture.shown().problem), ("text".into(), None));
}

#[test]
fn a_note_goes_to_the_trash_whole_or_not_at_all() {
    let fixture = Fixture::new("trash-half");
    let id = fixture.written("Today", "text");
    fixture.notes.save(&id).unwrap();
    fixture.notes.delete(&id).unwrap();
    fixture.lock_store(true);
    let refused = fixture.notes.trash_deleted();
    fixture.lock_store(false);
    assert_eq!(refused.unwrap_err(), "Cannot write to ~/share/Trash");
    assert_eq!(fixture.file_text("Today.txt"), "text");
    assert!(fixture.soft_file(&id).exists() && fixture.note(&id).saved);
    assert_eq!((fixture.names_in("share/Trash/files"), fixture.names_in("share/Trash/info")), (vec![], vec![]));
    fixture.notes.delete(&id).unwrap();
    fixture.notes.trash_deleted().unwrap();
    assert_eq!(fixture.names_in("share/Trash/files"), [format!("{id}.json"), "Today.txt".into()]);
    assert_eq!(fixture.names_in("Documents/Notes"), Vec::<String>::new());
}
