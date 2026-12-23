use crate::note::{Fingerprint, Note, SavedAs, fingerprint};
use nova_base::{files::rename_new, state_file};
use nova_notes_api::NOTE_MAX_BYTES;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const EXTENSION: &str = ".txt";
const UNNAMED: &str = "Note";
const STEM_MAX_CHARS: usize = 60;
const STEM_MAX_BYTES: usize = 180;
const COPIES_MAX: usize = 10_000;

pub(crate) fn stem(note: &Note) -> String {
    let name: String = note.name().chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let mut stem = String::new();
    for character in name.trim_start_matches(|c: char| c == '.' || c.is_whitespace()).chars().take(STEM_MAX_CHARS) {
        if stem.len() + character.len_utf8() > STEM_MAX_BYTES {
            break;
        }
        stem.push(character);
    }
    let stem = stem.trim_end();
    match stem.strip_suffix(EXTENSION).unwrap_or(stem).trim_end() {
        "" => UNNAMED.to_owned(),
        trimmed => trimmed.to_owned(),
    }
}

impl SavedAs {
    pub fn path_in(&self, folder: &Path) -> Option<PathBuf> {
        let plain = !self.name.contains(['/', '\0']) && !self.name.starts_with('.') && self.name.ends_with(EXTENSION);
        (plain && self.folder == folder).then(|| folder.join(&self.name))
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Found {
    Same,
    Changed(String),
    Missing,
    Foreign,
    Unknown,
}

pub(crate) fn look(path: &Path, holds: &Fingerprint) -> Found {
    // O_NOFOLLOW refuses a link with ELOOP, O_NONBLOCK keeps a FIFO from blocking the open:
    // https://man7.org/linux/man-pages/man2/open.2.html
    let opened = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    let file = match opened {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Found::Missing,
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Found::Foreign,
        Err(_) => return Found::Unknown,
    };
    match file.metadata() {
        Ok(metadata) if !metadata.is_file() => return Found::Foreign,
        Ok(_) => {}
        Err(_) => return Found::Unknown,
    }
    let mut bytes = Vec::new();
    if file.take(NOTE_MAX_BYTES as u64 + 1).read_to_end(&mut bytes).is_err() {
        return Found::Unknown;
    }
    if bytes.len() > NOTE_MAX_BYTES {
        return Found::Foreign;
    }
    let Ok(text) = String::from_utf8(bytes) else { return Found::Foreign };
    if fingerprint(&text) == *holds {
        return Found::Same;
    }
    let text = text.replace("\r\n", "\n");
    if fingerprint(&text) == *holds { Found::Same } else { Found::Changed(text) }
}

pub(crate) fn save(note: &Note, folder: &Path) -> std::io::Result<SavedAs> {
    std::fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(".nova-notes-{}.tmp", note.id));
    state_file::write_durable(&temporary, note.text.as_bytes())?;
    let stem = stem(note);
    let placed = place(note, folder, &stem, &temporary);
    if placed.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    let name = placed?;
    state_file::sync_folder_of(&folder.join(&name))?;
    Ok(SavedAs { folder: folder.to_owned(), name, stem, holds: fingerprint(&note.text), apart: false })
}

pub(crate) fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn place(note: &Note, folder: &Path, stem: &str, temporary: &Path) -> std::io::Result<String> {
    let own = note.file.as_ref().filter(|file| !file.apart).and_then(|file| Some((file, file.path_in(folder)?)));
    let unchanged = |file: &SavedAs, path: &Path| look(path, &file.holds) == Found::Same;
    if let Some((file, path)) = &own
        && (file.stem == stem || file.name == format!("{stem}{EXTENSION}"))
        && unchanged(file, path)
    {
        std::fs::rename(temporary, path)?;
        return Ok(file.name.clone());
    }
    let name = place_new(temporary, folder, stem)?;
    if let Some((file, path)) = &own
        && file.stem != stem
        && unchanged(file, path)
    {
        std::fs::remove_file(path)?;
    }
    Ok(name)
}

fn place_new(temporary: &Path, folder: &Path, stem: &str) -> std::io::Result<String> {
    for copy in 1..=COPIES_MAX {
        let name = if copy == 1 { format!("{stem}{EXTENSION}") } else { format!("{stem} {copy}{EXTENSION}") };
        match rename_new(temporary, &folder.join(&name)) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            placed => return placed.map(|()| name),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(title: &str) -> String {
        stem(&Note {
            id: "1".into(),
            title: title.into(),
            text: String::new(),
            pinned: false,
            color: 0,
            revision: 0,
            changed: 0,
            file: None,
        })
    }

    #[test]
    fn a_title_becomes_a_plain_file_name() {
        assert_eq!(named("Node.js"), "Node.js");
        assert_eq!(named("../../etc/passwd"), "-..-etc-passwd");
        assert_eq!(named(".drafts"), "drafts");
        assert_eq!(named(" .. "), "Note");
        assert_eq!(named("todo.txt"), "todo");
        assert_eq!(named(""), "Note");
        assert!(named(&"🙂".repeat(100)).len() <= STEM_MAX_BYTES);
    }

    #[test]
    fn a_file_s_path_stays_in_its_folder() {
        let file = |name: &str| SavedAs {
            folder: "/notes".into(),
            name: name.into(),
            stem: String::new(),
            holds: [0; 16],
            apart: false,
        };
        assert_eq!(file("a.txt").path_in(Path::new("/notes")), Some("/notes/a.txt".into()));
        for outside in ["../a.txt", "/etc/a.txt", ".a.txt", "a.sh"] {
            assert_eq!(file(outside).path_in(Path::new("/notes")), None, "{outside}");
        }
        assert_eq!(file("a.txt").path_in(Path::new("/elsewhere")), None);
    }
}
