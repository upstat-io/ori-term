//! What takes callers when no more files can be open.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{Error, Result};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

const FIRST: Duration = Duration::from_millis(10);
const LONGEST: Duration = Duration::from_secs(1);

/// Keeps a place for a file. At the limit a caller could not be taken, and as they go on
/// standing there, whoever waits for callers would be woken again at once, for ever. With the
/// place they are taken and let go of, so they hear that nobody has time for them.
pub struct Spare {
    place: RefCell<Option<OwnedFd>>,
    wait: Cell<Duration>,
}

impl Default for Spare {
    fn default() -> Self {
        Self::new()
    }
}

impl Spare {
    pub fn new() -> Self {
        Self { place: RefCell::new(place()), wait: Cell::new(FIRST) }
    }

    /// The next that comes. An error if they are gone again or were turned away.
    pub fn accept(&self, listener: &UnixListener) -> Result<UnixStream> {
        let mut kept = self.place.borrow_mut();
        let came = listener.accept();
        if kept.is_none() {
            *kept = place();
        }
        let full = match came {
            Err(why) if is_full(&why) => why,
            came => return came.map(|(line, _)| line),
        };
        if kept.take().is_none() {
            // Another thread was quicker when the place was free, below. Nothing tells when a file
            // is closed, so only time is left. It is short enough for whoever ends this meanwhile.
            std::thread::sleep(self.wait.get());
            self.wait.set((self.wait.get() * 2).min(LONGEST));
            return Err(full);
        }
        self.wait.set(FIRST);
        let (line, _) = listener.accept()?;
        *kept = place();
        if kept.is_some() {
            // Something was closed meanwhile, so there is room for them after all.
            return Ok(line);
        }
        // They hear that it is over, and their line keeps the place. If it was closed instead,
        // another thread could be quicker again.
        let _ = line.shutdown(Shutdown::Both);
        *kept = Some(line.into());
        Err(full)
    }
}

fn place() -> Option<OwnedFd> {
    File::open("/dev/null").ok().map(OwnedFd::from)
}

/// Whether this process, or the whole system, has as many files open as it may.
fn is_full(why: &Error) -> bool {
    matches!(why.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))
}
