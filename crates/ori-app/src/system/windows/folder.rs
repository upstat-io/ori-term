//! A folder that is written in by what programs on other computers send. It and those in it
//! are held open while they are written in, without leave for others to rename or delete
//! them, so a path through them leads nowhere else; and none that is a link is opened.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING, MoveFileExW};

pub struct Folder {
    path: PathBuf,
    held: Arc<File>,
    /// Those it lies in.
    _above: Vec<Arc<File>>,
}

fn hold(path: &Path, follow: bool) -> Result<File> {
    let link = if follow { 0 } else { FILE_FLAG_OPEN_REPARSE_POINT };
    // Windows heeds what is shared only for who asks for more than attributes: without the
    // right to list it, others could still exchange the folder.
    let folder = OpenOptions::new().access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | link).open(path)?;
    let about = folder.metadata()?;
    let plain = about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    if about.is_dir() && (plain || follow) { Ok(folder) } else { Err(ErrorKind::NotADirectory.into()) }
}

impl Folder {
    /// The one that the person chose, which may be a link. It is made if it is missing.
    pub fn open(path: &Path) -> Result<Self> {
        std::fs::create_dir_all(path)?;
        let path = path.canonicalize()?;
        Ok(Self { held: Arc::new(hold(&path, true)?), path, _above: Vec::new() })
    }

    pub fn sub(&self, name: &str) -> Result<Self> {
        let path = self.path.join(name);
        let above = self._above.iter().chain([&self.held]).cloned().collect();
        Ok(Self { held: Arc::new(hold(&path, false)?), path, _above: above })
    }

    /// Makes a folder in it. It fails if anything has that name.
    pub fn make(&self, name: &str) -> Result<()> {
        std::fs::create_dir(self.path.join(name))
    }

    /// Makes a file in it.
    pub fn create(&self, name: &str) -> Result<File> {
        OpenOptions::new().read(true).write(true).create_new(true).open(self.path.join(name))
    }

    /// Has the system treat a file of this folder as one from the internet, which it asks about
    /// before it runs it. A disk that cannot hold the mark is no reason to refuse the file.
    pub fn mark(&self, name: &str, _: &File) {
        let _ = std::fs::write(self.path.join(format!("{name}:Zone.Identifier")), "[ZoneTransfer]\r\nZoneId=3\r\n");
    }

    /// Whether something has that name, be it a link that leads nowhere.
    pub fn has(&self, name: &str) -> bool {
        self.path.join(name).symlink_metadata().is_ok()
    }

    /// Gives a file of this folder its name in that one. Unless it may take the place of a
    /// file, it fails with `AlreadyExists` if anything has it; a folder never makes way.
    pub fn put(&self, from: &str, to: &Self, name: &str, replace: bool) -> Result<()> {
        let there = to.path.join(name);
        if replace && there.symlink_metadata().is_ok_and(|t| t.is_dir()) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
        let (from, there) = (wide(&self.path.join(from)), wide(&there));
        // SAFETY: both texts end with a zero and outlive the call.
        let done = unsafe { MoveFileExW(from.as_ptr(), there.as_ptr(), if replace { MOVEFILE_REPLACE_EXISTING } else { 0 }) };
        if done != 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        std::fs::remove_file(self.path.join(name))
    }

    /// Takes a folder away that has nothing in it.
    pub fn remove_folder(&self, name: &str) -> Result<()> {
        std::fs::remove_dir(self.path.join(name))
    }

    pub fn names(&self) -> Result<Vec<String>> {
        Ok(std::fs::read_dir(&self.path)?.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
    }

    /// Gives the folder itself its time, once nothing more is put in it.
    pub fn settle(&self, modified: Option<i64>, _: Option<u32>) -> Result<()> {
        time(modified).map_or(Ok(()), |at| self.held.set_modified(at))
    }
}

fn time(at: Option<i64>) -> Option<SystemTime> {
    let (at, by) = (at?, Duration::from_nanos(at?.unsigned_abs()));
    if at < 0 { UNIX_EPOCH.checked_sub(by) } else { UNIX_EPOCH.checked_add(by) }
}

/// Gives a file its time, and has it be read only if its owner may not write it. That is all
/// that Windows has of such rights.
pub fn settle_file(file: &File, modified: Option<i64>, permissions: Option<u32>) -> Result<()> {
    if let Some(at) = time(modified) {
        file.set_modified(at)?;
    }
    if permissions.is_some_and(|p| p & 0o200 == 0) {
        let mut rights = file.metadata()?.permissions();
        rights.set_readonly(true);
        file.set_permissions(rights)?;
    }
    Ok(())
}

/// Opens a file to read it, unless it is another by now than the one that was looked at.
pub fn read_same(path: &Path, seen: &std::fs::Metadata) -> Result<File> {
    let file = OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    let now = file.metadata()?;
    let same = now.is_file() && now.creation_time() == seen.creation_time();
    if same { Ok(file) } else { Err(ErrorKind::NotFound.into()) }
}

pub fn permissions(of: &std::fs::Metadata) -> u32 {
    if of.permissions().readonly() { 0o555 } else { 0o777 }
}
