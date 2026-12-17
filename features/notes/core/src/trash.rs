use nova_base::{files::rename_new, state_file};
use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

const FOLDER_MODE: u32 = 0o700;
const INFO_MODE: u32 = 0o600;
const NAMES_MAX: usize = 10_000;
const DELETED_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

// The layout, the info file and the order of its creation:
// https://specifications.freedesktop.org/trash-spec/latest/
pub(crate) fn put(trash: &Path, path: &Path) -> std::io::Result<()> {
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        found => found.map(drop)?,
    }
    let (files, infos) = (trash.join("files"), trash.join("info"));
    for folder in [&files, &infos] {
        std::fs::DirBuilder::new().recursive(true).mode(FOLDER_MODE).create(folder)?;
    }
    let deleted = jiff::Zoned::now().strftime(DELETED_FORMAT);
    let info = format!("[Trash Info]\nPath={}\nDeletionDate={deleted}\n", escaped(path));
    for copy in 1..=NAMES_MAX {
        let mut taken_as = name.to_owned();
        if copy > 1 {
            taken_as.push(format!(".{copy}"));
        }
        let target = files.join(&taken_as);
        if std::fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        let mut info_name = taken_as;
        info_name.push(".trashinfo");
        let info_path = infos.join(info_name);
        let opened = std::fs::OpenOptions::new().write(true).create_new(true).mode(INFO_MODE).open(&info_path);
        let mut file = match opened {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let moved = file.write_all(info.as_bytes()).and_then(|()| file.sync_all()).and_then(|()| shift(path, &target));
        if moved.is_err() {
            let _ = std::fs::remove_file(&info_path);
        }
        return moved;
    }
    Err(ErrorKind::AlreadyExists.into())
}

fn shift(from: &Path, to: &Path) -> std::io::Result<()> {
    match rename_new(from, to) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            state_file::write_durable(to, &std::fs::read(from)?)?;
            std::fs::remove_file(from)
        }
        moved => moved,
    }
}

fn escaped(path: &Path) -> String {
    path.as_os_str().as_bytes().iter().fold(String::new(), |mut escaped, &byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "%{byte:02X}");
        }
        escaped
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_number_and_each_file_its_info() {
        let dir = nova_test_support::TempDir::new("notes-trash");
        let trash = dir.join("Trash");
        for text in ["first", "second"] {
            std::fs::write(dir.join("My note%.txt"), text).unwrap();
            put(&trash, &dir.join("My note%.txt")).unwrap();
        }
        assert_eq!(std::fs::read_to_string(trash.join("files/My note%.txt")).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(trash.join("files/My note%.txt.2")).unwrap(), "second");
        let info = std::fs::read_to_string(trash.join("info/My note%.txt.2.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/") && info.contains("My%20note%25.txt\nDeletionDate="), "{info}");
    }
}
