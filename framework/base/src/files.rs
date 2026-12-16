use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other);
    let (from, to) = (c(from)?, c(to)?);
    // SAFETY: both are NUL-terminated paths that live for the whole call.
    let renamed =
        unsafe { libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
    match renamed {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_never_replaces() {
        let dir = nova_test_support::TempDir::new("rename-new");
        let (from, taken, free) = (dir.join("from"), dir.join("taken"), dir.join("free"));
        std::fs::write(&from, "mine").unwrap();
        std::fs::write(&taken, "theirs").unwrap();
        assert_eq!(rename_new(&from, &taken).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "theirs");
        rename_new(&from, &free).unwrap();
        assert_eq!(std::fs::read_to_string(&free).unwrap(), "mine");
    }
}
