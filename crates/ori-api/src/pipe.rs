//! Lines between programs of one person on this machine: a socket in a folder that only they can
//! enter, or on Windows a pipe that only they can open. Both sides make sure of the other.

use std::io::{Read, Result, Write};
use std::path::Path;

#[cfg(unix)]
use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
#[cfg(windows)]
use ori_pty::windows::pipe::{Line as Stream, Listener};

/// Where others come to.
pub struct Door {
    listener: Listener,
    /// Never set: whoever closes the door comes in once more.
    #[cfg(windows)]
    woken: ori_pty::windows::Event,
}

/// One end. Reading and writing go on at the same time.
pub struct Line(Stream);

impl Door {
    /// Fails if somebody listens there already.
    #[cfg(unix)]
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            super::private(folder)?;
        }
        // One whose process had this number before and was killed.
        super::clear(path);
        Ok(Self { listener: Listener::bind(path)? })
    }

    /// Fails if somebody listens there already.
    #[cfg(windows)]
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self { listener: Listener::bind(&path.to_string_lossy())?, woken: ori_pty::windows::Event::new()? })
    }

    /// Waits for the next. None if they are gone again.
    pub fn next(&self) -> Option<Line> {
        #[cfg(unix)]
        let came = self.listener.accept().ok().map(|(stream, _)| stream);
        #[cfg(windows)]
        let came = self.listener.next(&self.woken).ok().flatten();
        came.map(Line)
    }
}

impl Line {
    /// Goes to whoever listens there, if that can only be this person. Somebody else could have
    /// been there first, and would hear what is said.
    #[cfg(unix)]
    pub fn to(path: &Path) -> Result<Self> {
        // One without a folder is in this one.
        super::is_private(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
        Stream::connect(path).map(Self)
    }

    /// Goes to whoever listens there, if that is this person. Somebody else could have taken the
    /// name first, and would hear what is said.
    #[cfg(windows)]
    pub fn to(path: &Path) -> Result<Self> {
        // A command from the prompt of an administrator is for the ordinary window it is in.
        Stream::connect_to_any_level(&path.to_string_lossy()).map(Self)
    }
}

impl Line {
    /// Ends it for both sides, and for whoever reads here. What was written still arrives.
    pub fn end(&self) {
        // It fails if the other side has left, which is as good.
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

impl Read for &Line {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        (&self.0).read(into)
    }
}

impl Read for Line {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        (&self.0).read(into)
    }
}

impl Write for &Line {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        (&self.0).write(bytes)
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}
