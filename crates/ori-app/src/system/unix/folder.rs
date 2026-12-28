//! A folder that is written in by what programs on other computers send. Everything goes by
//! an open folder and never by a path, and no link is followed, so nothing that somebody puts
//! there meanwhile leads elsewhere.

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Timespec, Timestamps};
use rustix::io::Errno;
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

pub struct Folder(OwnedFd);

const INTO: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

impl Folder {
    /// The one that the person chose, which may be a link. It is made if it is missing.
    pub fn open(path: &Path) -> Result<Self> {
        std::fs::create_dir_all(path)?;
        Ok(Self(rustix::fs::open(path, INTO.difference(OFlags::NOFOLLOW), Mode::empty())?))
    }

    pub fn sub(&self, name: &str) -> Result<Self> {
        Ok(Self(rustix::fs::openat(&self.0, name, INTO, Mode::empty())?))
    }

    /// Makes a folder in it. It fails if anything has that name.
    pub fn make(&self, name: &str) -> Result<()> {
        Ok(rustix::fs::mkdirat(&self.0, name, Mode::from_raw_mode(0o777))?)
    }

    /// Makes a file in it, for this user alone until it is whole.
    pub fn create(&self, name: &str) -> Result<File> {
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Ok(rustix::fs::openat(&self.0, name, flags, Mode::from_raw_mode(0o600))?.into())
    }

    /// Has the system treat a file of this folder as one from elsewhere, which it asks about
    /// before it runs it. Linux has no such mark. A disk that cannot hold it is no reason to
    /// refuse the file.
    pub fn mark(&self, _: &str, file: &File) {
        #[cfg(target_os = "macos")]
        {
            // Flags of a download that nobody has opened yet, when it came, and through what.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let _ = rustix::fs::fsetxattr(file, "com.apple.quarantine", format!("0081;{now:08x};{};", env!("ORI_NAME")).as_bytes(), rustix::fs::XattrFlags::empty());
        }
        #[cfg(not(target_os = "macos"))]
        let _ = file;
    }

    /// Whether something has that name, be it a link that leads nowhere.
    pub fn has(&self, name: &str) -> bool {
        rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    /// Gives a file of this folder its name in that one. Unless it may take the place of a
    /// file, it fails with `AlreadyExists` if anything has it; a folder never makes way.
    pub fn put(&self, from: &str, to: &Self, name: &str, replace: bool) -> Result<()> {
        if replace {
            return match rustix::fs::statat(&to.0, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(there) if FileType::from_raw_mode(there.st_mode as _) == FileType::Directory => Err(ErrorKind::AlreadyExists.into()),
                _ => Ok(rustix::fs::renameat(&self.0, from, &to.0, name)?),
            };
        }
        match rustix::fs::renameat_with(&self.0, from, &to.0, name, rustix::fs::RenameFlags::NOREPLACE) {
            // Not every file system knows how. An empty file of ours holds the name then, and
            // that is what the other one replaces.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
                drop(to.create(name)?);
                Ok(rustix::fs::renameat(&self.0, from, &to.0, name).inspect_err(|_| drop(to.remove(name)))?)
            }
            done => Ok(done?),
        }
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    /// Takes a folder away that has nothing in it.
    pub fn remove_folder(&self, name: &str) -> Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let entries = rustix::fs::Dir::read_from(&self.0)?;
        Ok(entries.flatten().filter_map(|e| Some(e.file_name().to_str().ok()?.to_string())).collect())
    }

    /// Gives the folder itself its time and rights, once nothing more is put in it.
    pub fn settle(&self, modified: Option<i64>, permissions: Option<u32>) -> Result<()> {
        settle(&self.0, modified, permissions.map(|p| p | 0o700))
    }
}

/// Gives a file its time and rights: those that a file of the person's may have at most, and
/// never those by which it would run as somebody else.
pub fn settle_file(file: &File, modified: Option<i64>, permissions: Option<u32>) -> Result<()> {
    settle(file, modified, Some(permissions.unwrap_or(0o666)))
}

fn settle(file: impl std::os::fd::AsFd, modified: Option<i64>, permissions: Option<u32>) -> Result<()> {
    if let Some(permissions) = permissions {
        rustix::fs::fchmod(&file, Mode::from_raw_mode((permissions & 0o777 & !umask()) as _))?;
    }
    if let Some(at) = modified {
        let time = Timespec { tv_sec: at.div_euclid(1_000_000_000) as _, tv_nsec: at.rem_euclid(1_000_000_000) as _ };
        rustix::fs::futimens(&file, &Timestamps { last_access: time, last_modification: time })?;
    }
    Ok(())
}

/// What the person's new files are not to allow. It can only be read by setting it, which
/// other threads would notice, so a program that knows it is asked: the system, or nobody.
fn umask() -> u32 {
    let told = std::fs::read_to_string("/proc/self/status").ok();
    let line = told.as_deref().and_then(|t| t.lines().find_map(|l| l.strip_prefix("Umask:")));
    line.and_then(|mask| u32::from_str_radix(mask.trim(), 8).ok()).unwrap_or(0o022)
}

/// Opens a file to read it, unless it is another by now than the one that was looked at.
/// A pipe put in its place would never end.
pub fn read_same(path: &Path, seen: &std::fs::Metadata) -> Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(path)?;
    let now = file.metadata()?;
    let same = now.is_file() && (now.dev(), now.ino()) == (seen.dev(), seen.ino());
    if same { Ok(file) } else { Err(Error::from(ErrorKind::NotFound)) }
}

pub fn permissions(of: &std::fs::Metadata) -> u32 {
    of.mode() & 0o7777
}
