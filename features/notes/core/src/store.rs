use crate::note::Note;
use nova_base::state_file;
use nova_log::Logger;
use nova_notes_api::{NOTE_COLORS, NOTE_MAX_BYTES};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "json";
const FOLDER_MODE: u32 = 0o700;
const ID_MAX_CHARS: usize = 32;
const JSON_BYTES_PER_BYTE: usize = 6;
const AROUND_THE_TEXT_BYTES: usize = 64 * 1024;
const READ_MAX_BYTES: usize = NOTE_MAX_BYTES * JSON_BYTES_PER_BYTE + AROUND_THE_TEXT_BYTES;

pub(crate) struct Store {
    pub folder: PathBuf,
}

impl Store {
    pub fn path(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.{EXTENSION}"))
    }

    pub fn write(&self, note: &Note) -> std::io::Result<()> {
        std::fs::DirBuilder::new().recursive(true).mode(FOLDER_MODE).create(&self.folder)?;
        let bytes = serde_json::to_vec(note).map_err(std::io::Error::other)?;
        state_file::write_durable(&self.path(&note.id), &bytes)
    }

    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        let path = self.path(id);
        match std::fs::remove_file(&path) {
            Ok(()) => state_file::sync_folder_of(&path),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn ids(&self, logger: &Logger) -> Vec<String> {
        let entries = match std::fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    logger.warn(crate::LOG_SOURCE, &format!("can't read {}: {e}", self.folder.display()));
                }
                return Vec::new();
            }
        };
        entries.flatten().filter_map(|entry| id_of(&entry.path())).collect()
    }

    pub fn read(&self, id: &str, logger: &Logger) -> Option<Note> {
        let path = self.path(id);
        let mut bytes = Vec::new();
        let read =
            std::fs::File::open(&path).and_then(|file| file.take(READ_MAX_BYTES as u64 + 1).read_to_end(&mut bytes));
        if let Err(e) = read {
            logger.warn(crate::LOG_SOURCE, &format!("can't read {}: {e}", path.display()));
            return None;
        }
        match understood(&bytes, id) {
            Ok(note) => Some(note),
            Err(problem) => {
                self.set_aside(&path, &problem, logger);
                None
            }
        }
    }

    fn set_aside(&self, path: &Path, problem: &str, logger: &Logger) {
        let mut aside = path.as_os_str().to_owned();
        aside.push(format!(".unreadable-{}", jiff::Timestamp::now().as_nanosecond()));
        let aside = PathBuf::from(aside);
        match nova_base::files::rename_new(path, &aside) {
            Ok(()) => logger.warn(
                crate::LOG_SOURCE,
                &format!("{} isn't a note ({problem}), set aside as {}", path.display(), aside.display()),
            ),
            Err(e) => logger.warn(crate::LOG_SOURCE, &format!("can't set {} aside: {e}", path.display())),
        }
    }
}

fn understood(bytes: &[u8], id: &str) -> Result<Note, String> {
    if bytes.len() > READ_MAX_BYTES {
        return Err("too big".into());
    }
    // serde_json's message quotes what it found, which here is the note's own text:
    // https://docs.rs/serde_json/latest/serde_json/struct.Error.html
    let note: Note = serde_json::from_slice(bytes).map_err(|e| format!("line {} column {}", e.line(), e.column()))?;
    match note.id == id && note.text.len() <= NOTE_MAX_BYTES && note.color < NOTE_COLORS {
        true => Ok(note),
        false => Err("out of bounds".into()),
    }
}

fn id_of(path: &Path) -> Option<String> {
    let id = path.file_stem()?.to_str()?;
    let plain = !id.is_empty() && id.len() <= ID_MAX_CHARS && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    (plain && path.extension()? == EXTENSION).then(|| id.to_owned())
}
