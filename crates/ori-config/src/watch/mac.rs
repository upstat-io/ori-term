//! Folders that lie on the volume for data but have no name of their own at the root: those
//! behind `/home`, or a link that `/etc/synthetic.conf` makes. Their real path begins with
//! that volume, while the system leaves it out where it tells of changes, and what the library
//! hears under one name it does not look for under the other.

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2_core_foundation::{CFArray, CFString};
use objc2_core_services::{
    ConstFSEventStreamRef, FSEventStreamContext, FSEventStreamCreate, FSEventStreamEventFlags, FSEventStreamEventId, FSEventStreamInvalidate, FSEventStreamRef, FSEventStreamRelease, FSEventStreamStart, FSEventStreamStop,
    kFSEventStreamCreateFlagFileEvents, kFSEventStreamCreateFlagNoDefer, kFSEventStreamEventIdSinceNow,
};
use std::ffi::{CStr, OsStr, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

// The bindings have it only with one more dependency.
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C-unwind" {
    fn FSEventStreamSetDispatchQueue(stream: FSEventStreamRef, queue: Option<&DispatchQueue>);
}

const VOLUME: &str = "/System/Volumes/Data";

/// The name by which the system tells of a folder, if the library does not know that one.
pub fn told_as(directory: &Path) -> Option<PathBuf> {
    let real = directory.canonicalize().ok()?;
    Some(Path::new("/").join(real.strip_prefix(VOLUME).ok()?))
}

/// Gets the name of what changed in the folder, or none if something was missed.
type Changed = dyn Fn(Option<&OsStr>) + Send;

struct Hears {
    told_as: PathBuf,
    changed: Box<Changed>,
}

/// Tells of changes in one folder for as long as it is kept, on a thread that the system lends
/// for each.
pub struct Stream {
    stream: FSEventStreamRef,
    queue: DispatchRetained<DispatchQueue>,
    hears: *mut Hears,
}

// SAFETY: the system lets a stream be ended from any thread, and what hears may be sent to one.
unsafe impl Send for Stream {}

impl Stream {
    pub fn new(told_as: PathBuf, changed: impl Fn(Option<&OsStr>) + Send + 'static) -> Option<Self> {
        let path = CFString::from_str(told_as.to_str()?);
        let paths = CFArray::from_retained_objects(&[path]);
        let hears = Box::into_raw(Box::new(Hears { told_as, changed: Box::new(changed) }));
        let mut context = FSEventStreamContext { version: 0, info: hears.cast(), retain: None, release: None, copyDescription: None };
        let flags = kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagNoDefer;
        // SAFETY: the list holds strings, and the context, which is copied, points to what lives
        // until the stream has ended.
        let stream = unsafe { FSEventStreamCreate(None, Some(hear), &mut context, paths.as_opaque(), kFSEventStreamEventIdSinceNow, 0.0, flags) };
        if stream.is_null() {
            // SAFETY: nobody got it.
            drop(unsafe { Box::from_raw(hears) });
            return None;
        }
        // From here on its end takes care of the rest.
        let made = Self { stream, queue: DispatchQueue::new("ori-watch", None), hears };
        // SAFETY: the stream is there, and gets its queue once and before it starts.
        let started = unsafe {
            FSEventStreamSetDispatchQueue(stream, Some(&made.queue));
            FSEventStreamStart(stream)
        };
        started.then_some(made)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: it has a queue, as it must to be ended so, and is used no more after this. One
        // that did not start may be stopped too.
        unsafe {
            FSEventStreamStop(self.stream);
            FSEventStreamInvalidate(self.stream);
            FSEventStreamRelease(self.stream);
        }
        // What is being told right now is through after this.
        self.queue.exec_sync(|| {});
        // SAFETY: it was made by a box, and nobody is told anything any more.
        drop(unsafe { Box::from_raw(self.hears) });
    }
}

unsafe extern "C-unwind" fn hear(_: ConstFSEventStreamRef, hears: *mut c_void, count: usize, paths: NonNull<c_void>, flags: NonNull<FSEventStreamEventFlags>, _: NonNull<FSEventStreamEventId>) {
    // SAFETY: it is what the stream was made with, and lives until that has ended.
    let hears = unsafe { &*hears.cast::<Hears>() };
    for at in 0..count {
        // SAFETY: there are as many paths, each with a zero at its end, and flags as are said.
        let (path, flags) = unsafe { (CStr::from_ptr(*paths.cast::<*const c_char>().as_ptr().add(at)), *flags.as_ptr().add(at)) };
        let path = Path::new(OsStr::from_bytes(path.to_bytes()));
        if flags & objc2_core_services::kFSEventStreamEventFlagMustScanSubDirs != 0 {
            (hears.changed)(None);
        } else if path.parent() == Some(&hears.told_as) {
            // What lies deeper is told too, and is nobody's business.
            (hears.changed)(path.file_name());
        }
    }
}
