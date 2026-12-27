//! Files that are there whole or not at all.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

/// How a file is put in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct How {
    /// Only this user can read it. Otherwise it keeps the rights of the one it replaces.
    pub private: bool,
    /// It is on the disk before it takes the place, so that a power cut leaves the old or
    /// the new. That can take long, and few files are worth it.
    pub synced: bool,
}

/// Puts a file in its place at once: whoever reads sees the old or the new, never a half. If
/// that fails, the old one stays. A link that has the name is replaced and not followed, so
/// that nobody else decides where it is written.
pub fn replace(path: &Path, bytes: &[u8], how: How) -> Result<()> {
    let part = part(path)?;
    // One left behind by a process that had the same number.
    let _ = std::fs::remove_file(&part);
    let write = || {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if how.private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        let mut file = options.open(&part)?;
        if !how.private && let Ok(old) = std::fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(bytes)?;
        if how.synced {
            file.sync_all()?;
        }
        drop(file);
        std::fs::rename(&part, path)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&part)))
}

/// Makes a folder but none above it, and says whether it is there. The app makes the one that
/// holds all it keeps at its start and never again: whoever removes the app takes that away, also
/// while a window is open, and nothing may come back after that.
pub fn folder(path: &Path) -> Result<bool> {
    match std::fs::create_dir(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) if path.is_dir() => Ok(true),
        Err(e) => Err(e),
    }
}

/// Where it is until it is whole: beside its place, with the number of this process.
fn part(path: &Path) -> Result<PathBuf> {
    let mut name: OsString = path.file_name().ok_or(ErrorKind::InvalidInput)?.into();
    name.push(format!(".{}.part", std::process::id()));
    Ok(path.with_file_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_made_only_where_the_one_above_it_is() {
        let root = place("above");
        let (inner, file) = (root.join("a"), root.join("f"));
        assert!(!folder(&inner.join("b")).unwrap() && !inner.exists());
        assert!(folder(&inner).unwrap() && folder(&inner).unwrap() && folder(&inner.join("b")).unwrap());
        std::fs::write(&file, "").unwrap();
        assert!(folder(&file).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn place(name: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_file_is_replaced_whole_and_nothing_else_is_left() {
        let folder = place("whole");
        let file = folder.join("a.json");
        for (text, synced) in [("one", false), ("two", true)] {
            replace(&file, text.as_bytes(), How { synced, ..How::default() }).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        // A folder cannot be replaced by a file.
        std::fs::create_dir_all(folder.join("b/c")).unwrap();
        assert!(replace(&folder.join("b"), b"three", How::default()).is_err());
        assert!(replace(&folder.join("none/a"), b"three", How::default()).is_err());
        let mut names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["a.json", "b"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn rights_stay_unless_only_the_person_may_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = place("rights");
        let file = folder.join("a");
        let rights = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        replace(&file, b"new", How::default()).unwrap();
        assert_eq!(rights(), 0o644);
        replace(&file, b"new", How { private: true, ..How::default() }).unwrap();
        assert_eq!(rights(), 0o600);
        // What a link leads to is not touched.
        let other = folder.join("other");
        std::fs::write(&other, "theirs").unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        replace(&file, b"new", How { private: true, ..How::default() }).unwrap();
        assert_eq!((std::fs::read_to_string(&other).unwrap(), rights()), ("theirs".into(), 0o600));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
