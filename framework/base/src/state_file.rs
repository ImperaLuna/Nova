use serde::Serialize;
use std::fs::File;
use std::path::{Path, PathBuf};

const MODE: u32 = 0o600;

pub fn save(path: &Path, saved: &impl Serialize) -> std::io::Result<()> {
    write(path, &serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?)
}

pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (partial, _) = write_partial(path, bytes)?;
    std::fs::rename(partial, path)
}

pub fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (partial, file) = write_partial(path, bytes)?;
    file.sync_all()?;
    std::fs::rename(partial, path)?;
    sync_folder_of(path)
}

pub fn sync_folder_of(path: &Path) -> std::io::Result<()> {
    path.parent().map_or(Ok(()), |dir| File::open(dir)?.sync_all())
}

fn write_partial(path: &Path, bytes: &[u8]) -> std::io::Result<(PathBuf, File)> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    // `create_new` fails on any entry already there, a link included:
    // https://doc.rust-lang.org/std/fs/struct.OpenOptions.html#method.create_new
    match std::fs::remove_file(&partial) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(MODE).open(&partial)?;
    file.write_all(bytes)?;
    Ok((partial, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn saves_privately_over_a_stale_partial_file() {
        let dir = nova_test_support::TempDir::new("state-file");
        let path = dir.join("feature.json");
        save(&path, &serde_json::json!({"a": 1})).unwrap();
        std::fs::write(path.with_extension("json.partial"), "left by a crash").unwrap();
        save(&path, &serde_json::json!({"a": 2})).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["a"], 2);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, MODE);
        assert!(!path.with_extension("json.partial").exists());
    }

    #[test]
    fn a_durable_write_replaces_privately_and_leaves_no_partial_file() {
        let dir = nova_test_support::TempDir::new("state-file-durable");
        let path = dir.join("new/folder/note.json");
        write_durable(&path, b"first").unwrap();
        write_durable(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, MODE);
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}
