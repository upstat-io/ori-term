//! Files and shared memory in which programs hand pictures over. The name comes from whatever
//! writes to the terminal, which may be a program on another computer or a file that was
//! printed, so it may name anything.

use crate::system;
use ori_vt::terminal::{Medium, Named};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Has to be in the path of a file that is to be deleted.
const MARK: &str = "tty-graphics-protocol";

/// Reads what is named, and takes it away if it was put there only for that.
pub fn read(named: &Named) -> Option<Vec<u8>> {
    match named.medium {
        Medium::File => Some(file(named, &path(&named.name)?)?.0),
        Medium::Temporary => {
            let (data, path) = file(named, &path(&named.name)?)?;
            remove(&path, &temporary());
            Some(data)
        }
        Medium::Shared => shared(named),
    }
}

fn path(name: &[u8]) -> Option<PathBuf> {
    let path = PathBuf::from(std::str::from_utf8(name).ok().filter(|n| !n.contains('\0'))?);
    // Only to look at a name of another computer would tell that one who is here.
    (path.is_absolute() && system::is_local(&path)).then_some(path)
}

/// Where programs put files for a short time.
fn temporary() -> Vec<PathBuf> {
    let known = [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into(), "/dev/shm".into()];
    known.iter().filter_map(|p| p.canonicalize().ok()).filter(|p| p.parent().is_some()).collect()
}

/// Whether nothing there is a picture, and to open it could do harm or never end.
fn is_refused(path: &Path) -> bool {
    let within = |places: &[&str]| places.iter().any(|p| path.starts_with(p));
    cfg!(unix) && within(&["/proc", "/sys", "/dev", "/run"]) && !within(&["/dev/shm", "/run/shm"]) && !temporary().iter().any(|t| path.starts_with(t))
}

/// Reads a plain file. Returns where it is once all links are followed, too.
fn file(named: &Named, path: &Path) -> Option<(Vec<u8>, PathBuf)> {
    let path = path.canonicalize().ok()?;
    let before = path.metadata().ok()?;
    if is_refused(&path) || !before.is_file() {
        return None;
    }
    let file = open(&path)?;
    // Another may have been put there meanwhile.
    let opened = file.metadata().ok()?;
    if !opened.is_file() || !is_same(&before, &opened) {
        return None;
    }
    Some((take(file, named, opened.len())?, path))
}

fn take(mut file: File, named: &Named, length: u64) -> Option<Vec<u8>> {
    let size = length.checked_sub(named.offset)?.min(named.most as u64);
    file.seek(SeekFrom::Start(named.offset)).ok()?;
    let mut data = Vec::with_capacity(size as usize);
    file.take(size).read_to_end(&mut data).ok()?;
    Some(data)
}

/// Opens it without waiting, should it have become a pipe, and without following a link.
fn open(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    options.open(path).ok()
}

#[cfg(unix)]
fn is_same(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn is_same(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.created().ok() == b.created().ok()
}

/// Deletes a file that lies in one of these places and says what it is for.
fn remove(path: &Path, places: &[PathBuf]) {
    let known = places.iter().any(|t| path.starts_with(t)) && path.to_string_lossy().contains(MARK);
    // Its folders may have been turned into links to elsewhere since.
    if known && path.canonicalize().is_ok_and(|now| now == path) {
        let _ = std::fs::remove_file(path);
    }
}

/// Whether shared memory of this owner is read, and if so, whether it is unlinked then. A
/// program that was run with more rights made its own as root. Nobody else's is touched, as
/// whoever writes to the terminal may name anything.
#[cfg(unix)]
fn trust(owner: u32, us: u32) -> Option<bool> {
    (owner == us || owner == 0).then_some(owner == us)
}

#[cfg(unix)]
fn us() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// The name of shared memory, which has no folders.
#[cfg(all(unix, not(target_os = "macos")))]
fn plain(name: &[u8]) -> Option<&str> {
    let name = std::str::from_utf8(name).ok()?;
    let name = name.strip_prefix('/').unwrap_or(name);
    (!name.is_empty() && name.len() < 255 && !name.starts_with('.') && !name.contains(['/', '\0'])).then_some(name)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn shared(named: &Named) -> Option<Vec<u8>> {
    shared_in(named, Path::new("/dev/shm"), us())
}

/// It is a file like others there, but a pipe or a link may have its name. For one that is
/// not there the system is asked only once.
#[cfg(all(unix, not(target_os = "macos")))]
fn shared_in(named: &Named, place: &Path, us: u32) -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let path = place.join(plain(&named.name)?);
    let before = path.symlink_metadata().ok()?;
    let unlinks = trust(before.uid(), us).filter(|_| before.is_file())?;
    let file = open(&path)?;
    // Another may have been put there meanwhile.
    let opened = file.metadata().ok()?;
    if !is_same(&before, &opened) {
        return None;
    }
    let data = take(file, named, opened.len())?;
    if unlinks {
        let _ = std::fs::remove_file(path);
    }
    Some(data)
}

/// The name stays as it came, as programs in a sandbox have one with a group in front. It is
/// not looked up among files.
#[cfg(target_os = "macos")]
fn shared(named: &Named) -> Option<Vec<u8>> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;
    let name = std::ffi::CString::new(named.name.as_slice()).ok().filter(|n| !n.is_empty())?;
    // SAFETY: the name ends with a zero, and what is opened belongs to nobody else.
    let memory = unsafe {
        let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY);
        (fd >= 0).then(|| File::from_raw_fd(fd))?
    };
    let known = memory.metadata().ok()?;
    let unlinks = trust(known.uid(), us())?;
    let size = known.len().checked_sub(named.offset)?.min(named.most as u64) as usize;
    let end = named.offset as usize + size;
    if size == 0 {
        return None;
    }
    // SAFETY: as much is mapped as is read, and it cannot shrink, as its size is set only
    // once there. Others may write to it meanwhile, which changes no more than the picture.
    let data = unsafe {
        let start = libc::mmap(std::ptr::null_mut(), end, libc::PROT_READ, libc::MAP_SHARED, memory.as_raw_fd(), 0);
        if start == libc::MAP_FAILED {
            return None;
        }
        let mut data = Vec::<u8>::with_capacity(size);
        std::ptr::copy_nonoverlapping(start.cast::<u8>().add(named.offset as usize), data.as_mut_ptr(), size);
        data.set_len(size);
        libc::munmap(start, end);
        if unlinks {
            libc::shm_unlink(name.as_ptr());
        }
        data
    };
    Some(data)
}

/// The console of the system passes none of the commands on that would name any.
#[cfg(not(unix))]
fn shared(_: &Named) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/given-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root.canonicalize().unwrap())
        }

        fn put(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"0123456789").unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn named(name: impl AsRef<Path>, offset: u64, most: usize) -> Named {
        Named { name: name.as_ref().to_str().unwrap().into(), medium: Medium::File, offset, most }
    }

    #[test]
    fn a_plain_file_is_read_from_where_and_as_far_as_asked() {
        let folder = Folder::new("plain");
        let path = folder.put("a");
        assert_eq!(read(&named(&path, 0, 99)).unwrap(), b"0123456789");
        assert_eq!(read(&named(&path, 3, 4)).unwrap(), b"3456");
        assert_eq!(read(&named(&path, 11, 4)), None);
        assert_eq!(read(&named(folder.0.join("b"), 0, 99)), None);
        assert_eq!(read(&named(&folder.0, 0, 99)), None);
        assert_eq!(read(&named("a", 0, 99)), None);
        assert_eq!(read(&Named { name: [path.to_str().unwrap().as_bytes(), b"\0"].concat(), ..named("", 0, 9) }), None);
        assert!(path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn devices_pipes_and_what_the_system_tells_are_not_opened() {
        let folder = Folder::new("odd");
        for path in ["/dev/zero", "/dev/null", "/proc/self/environ", "/proc/self/cmdline", "/sys/kernel/uevent_seqnum", "/tmp/../dev/zero"] {
            assert_eq!(read(&named(path, 0, 99)), None, "{path}");
        }
        // Nor by way of a link.
        let link = folder.0.join("link");
        std::os::unix::fs::symlink("/proc/self/environ", &link).unwrap();
        assert_eq!(read(&named(&link, 0, 99)), None);
        let pipe = folder.0.join("pipe");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: the name ends with a zero.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(read(&named(&pipe, 0, 99)), None);
        // Should one take the place of a file at the last moment, that does not wait either.
        assert!(open(&pipe).is_some());
        assert!(open(&link).is_none());
    }

    #[test]
    fn a_file_is_deleted_only_in_a_place_for_such_and_with_the_mark() {
        let folder = Folder::new("temporary");
        let places = [folder.0.join("tmp")];
        let marked = folder.put("tmp/tty-graphics-protocol-1");
        let deep = folder.put("tmp/tty-graphics-protocol/2");
        let plain = folder.put("tmp/3");
        let beside = folder.put("tmpX/tty-graphics-protocol-4");
        let above = folder.put("tty-graphics-protocol-5");
        for path in [&marked, &deep, &plain, &beside, &above] {
            remove(path, &places);
        }
        assert_eq!([&marked, &deep, &plain, &beside, &above].map(|p| p.exists()), [false, false, true, true, true]);
        // One that is only said to be there is looked for where it is.
        let around = folder.0.join("tmp/../tty-graphics-protocol-5");
        let (_, found) = file(&named(&around, 0, 9), &around).unwrap();
        assert_eq!(found, above);
        remove(&around, &places);
        assert!(above.exists());
        // This folder is no place for such files, so what is read here stays.
        assert!(read(&Named { medium: Medium::Temporary, ..named(&above, 0, 9) }).is_some());
        assert!(above.exists());
    }

    #[cfg(unix)]
    #[test]
    fn shared_memory_of_others_is_left_alone() {
        // Root's is read, but only our own is unlinked.
        assert_eq!([(7, 7), (0, 7), (8, 7), (0, 0), (8, 0)].map(|(owner, us)| trust(owner, us)), [Some(true), Some(false), None, Some(true), None]);
        #[cfg(not(target_os = "macos"))]
        {
            let folder = Folder::new("others");
            let path = folder.put("memory");
            if us() != 0 {
                assert_eq!(shared_in(&named("/memory", 0, 99), &folder.0, us() + 1), None);
            }
            assert!(path.exists());
        }
    }

    /// Of its own size, under a name that nothing else has.
    #[cfg(target_os = "macos")]
    #[test]
    fn shared_memory_is_mapped_as_far_as_it_goes_and_given_back() {
        let name = format!("ori-given-{}", std::process::id());
        let make = || {
            let name = std::ffi::CString::new(name.as_str()).unwrap();
            // SAFETY: the name ends with a zero, and as much is mapped as there is.
            unsafe {
                let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600);
                assert!(fd >= 0 && libc::ftruncate(fd, 10) == 0);
                let start = libc::mmap(std::ptr::null_mut(), 10, libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
                assert!(start != libc::MAP_FAILED);
                std::ptr::copy_nonoverlapping(b"0123456789".as_ptr(), start.cast(), 10);
                libc::munmap(start, 10);
                libc::close(fd);
            }
        };
        make();
        assert_eq!(shared(&named(&name, 2, 3)).unwrap(), b"234");
        assert_eq!(shared(&named(&name, 0, 3)), None);
        make();
        // The system gives whole pages.
        assert!(shared(&named(&name, 1 << 40, 3)).is_none());
        assert!(shared(&named(&name, 0, usize::MAX)).unwrap().starts_with(b"0123456789"));
        assert_eq!(shared(&named("", 0, 3)), None);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn shared_memory_has_a_plain_name_and_is_given_back() {
        let folder = Folder::new("shared");
        let path = folder.put("memory");
        folder.put("in/side");
        std::os::unix::fs::symlink(&path, folder.0.join("link")).unwrap();
        for name in ["/in/side", "../x", "/", "", "link", "in", "/none"] {
            assert_eq!(shared_in(&named(name, 0, 99), &folder.0, us()), None, "{name}");
        }
        assert_eq!(shared_in(&named("/memory", 2, 3), &folder.0, us()).unwrap(), b"234");
        assert!(!path.exists());
    }
}
